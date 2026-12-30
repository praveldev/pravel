//! Applications: configuration, initialization, serving and shutdown.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use pravel_common::{CanActivate, ExceptionFilter, Interceptor, PipeTransform, Result, Value};

use crate::{
    AppError, CompiledRoute, Export, HttpAdapter, HttpsOptions, ListenAddress, Module, RouteInfo,
    ServeOptions, ShutdownHandle, VersioningOptions,
    compiler::{RouteSettings, compile_routes},
    connected::{ConnectedServer, HandlerRegistry, count_transport_handlers, no_routes},
    graph::ModuleGraph,
    pipeline::Enhancers,
    servers::Servers,
    shutdown::{Signals, StopRequest},
};

/// Default maximum body size, the one of Express: 100 KiB.
const DEFAULT_BODY_LIMIT: usize = 100 * 1024;

/// Default time shutdown waits for running requests.
const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

/// An application without HTTP (`INestApplicationContext`).
pub struct ApplicationContext<M> {
    root: Arc<M>,
    graph: ModuleGraph,
}

impl<M: Module> ApplicationContext<M> {
    /// Runs the init hooks. When one fails, runs the shutdown hooks and returns the original error.
    pub(crate) async fn start(root: Arc<M>, graph: ModuleGraph) -> Result<Self, AppError> {
        let mut context = Self { root, graph };
        let mut stop = StopRequest::never();
        if let Err(error) = context.graph.run_init_hooks(&mut stop, None).await {
            // The caller never gets the context, so nobody else could release its resources.
            // Errors of these hooks are already logged.
            let _ = context.close().await;
            return Err(error);
        }
        Ok(context)
    }

    /// Returns a provider exported by the root module (`get`). Does not compile when it is not exported.
    pub fn get<T: ?Sized>(&self) -> Arc<T>
    where
        M: Export<T>,
    {
        self.root.get()
    }

    /// Runs all shutdown hooks once (`close`). Later calls do nothing.
    /// Returns the first hook error after running every hook.
    ///
    /// Dropping the future skips the remaining hooks for good, so do not wrap it in a timeout; put timeouts inside
    /// the hooks.
    pub async fn close(&mut self) -> Result<(), AppError> {
        self.graph.shutdown(None, async {}).await
    }
}

/// An HTTP application (`INestApplication`).
pub struct App<M, A: HttpAdapter> {
    root: Arc<M>,
    graph: ModuleGraph,
    /// Taken by `init`.
    adapter: Option<A>,
    /// Set when `init` starts, because a failed one cannot be repeated.
    init_started: bool,
    /// Set by a successful `init`.
    ready: Option<Ready<A::Service>>,
    globals: Enhancers,
    /// Prefix, versioning and body limit, which shape the routes.
    settings: RouteSettings,
    shutdown_timeout: Option<Duration>,
    header_read_timeout: Option<Duration>,
    max_connections: Option<usize>,
    https: Option<HttpsOptions>,
    shutdown_on_signals: bool,
    /// Installed by `init` or `listen` when `shutdown_on_signals` is set.
    signals: Option<Signals>,
    shutdown: ShutdownHandle,
    /// Started by `run`, in order.
    ///
    /// Only methods that take `&mut self` touch it. The mutex is there so that the application is `Sync`, and
    /// can be shared between tasks; it is never locked.
    connected: Mutex<Vec<Box<dyn ConnectedServer>>>,
    /// Run by `init`, in order. Kept in a mutex for the same reason as `connected`.
    on_routes: Mutex<Vec<RoutesHook>>,
}

/// A function that `App::on_routes` keeps until `init`.
type RoutesHook = Box<dyn FnOnce(&[CompiledRoute]) -> Result<(), AppError> + Send>;

/// Returns the content of a mutex that is reached through `&mut`, so that nothing can hold it. Poison is ignored:
/// the content stays usable.
fn exclusive<T>(mutex: &mut Mutex<T>) -> &mut T {
    mutex.get_mut().unwrap_or_else(PoisonError::into_inner)
}

/// Logs one warning when handlers of other transports are declared and nothing serves them (rule MP8).
fn warn_unserved_handlers(count: usize) {
    if count > 0 {
        tracing::warn!(
            "{count} handlers of other transports, such as message handlers, are declared but no server is connected: they are ignored"
        );
    }
}

/// What `init` produces.
struct Ready<S> {
    service: S,
    routes: Vec<CompiledRoute>,
}

impl<M: Module, A: HttpAdapter> App<M, A> {
    /// Creates an application that is not initialized.
    pub(crate) fn new(root: Arc<M>, graph: ModuleGraph, adapter: A) -> Self {
        Self {
            root,
            graph,
            adapter: Some(adapter),
            init_started: false,
            ready: None,
            globals: Enhancers::default(),
            settings: RouteSettings {
                body_limit: DEFAULT_BODY_LIMIT,
                ..RouteSettings::default()
            },
            shutdown_timeout: Some(DEFAULT_SHUTDOWN_TIMEOUT),
            header_read_timeout: ServeOptions::default().header_read_timeout,
            max_connections: None,
            https: None,
            shutdown_on_signals: false,
            signals: None,
            shutdown: ShutdownHandle::default(),
            connected: Mutex::new(Vec::new()),
            on_routes: Mutex::new(Vec::new()),
        }
    }

    /// Returns a provider exported by the root module (`get`). Does not compile when it is not exported.
    pub fn get<T: ?Sized>(&self) -> Arc<T>
    where
        M: Export<T>,
    {
        self.root.get()
    }

    /// Adds a global guard after the `app_guard` ones (`useGlobalGuards`). Has no effect after `init`.
    pub fn use_global_guards<G: CanActivate>(&mut self, guard: G) -> &mut Self {
        self.warn_if_initialized("use_global_guards");
        self.globals.add_guard(guard);
        self
    }

    /// Adds a global interceptor after the `app_interceptor` ones (`useGlobalInterceptors`). Has no effect after `init`.
    pub fn use_global_interceptors<I: Interceptor>(&mut self, interceptor: I) -> &mut Self {
        self.warn_if_initialized("use_global_interceptors");
        self.globals.add_interceptor(interceptor);
        self
    }

    /// Adds a global pipe after the `app_pipe` ones (`useGlobalPipes`). Has no effect after `init`.
    pub fn use_global_pipes<P: PipeTransform<Value, Output = Value>>(
        &mut self,
        pipe: P,
    ) -> &mut Self {
        self.warn_if_initialized("use_global_pipes");
        self.globals.add_pipe(pipe);
        self
    }

    /// Adds a global filter (`useGlobalFilters`). It is tried before those registered earlier.
    /// Has no effect after `init`.
    pub fn use_global_filters<F: ExceptionFilter>(&mut self, filter: F) -> &mut Self {
        self.warn_if_initialized("use_global_filters");
        self.globals.add_filter(filter);
        self
    }

    /// Prefixes every route (`setGlobalPrefix`). Has no effect after `init`.
    pub fn set_global_prefix(&mut self, prefix: &str) -> &mut Self {
        self.set_global_prefix_excluding(prefix, [] as [RouteInfo; 0])
    }

    /// Prefixes every route except those that match one of `exclude` (`setGlobalPrefix(prefix, { exclude })`).
    /// Paths are written without the prefix. Has no effect after `init`.
    pub fn set_global_prefix_excluding<I, R>(&mut self, prefix: &str, exclude: I) -> &mut Self
    where
        I: IntoIterator<Item = R>,
        R: Into<RouteInfo>,
    {
        self.warn_if_initialized("set_global_prefix");
        prefix.clone_into(&mut self.settings.prefix);
        self.settings.prefix_exclude = exclude.into_iter().map(Into::into).collect();
        self
    }

    /// Turns versioning on (`enableVersioning`). Without it, versions declared on routes are ignored, as in NestJS.
    /// Has no effect after `init`.
    pub fn enable_versioning(&mut self, options: VersioningOptions) -> &mut Self {
        self.warn_if_initialized("enable_versioning");
        self.settings.versioning = Some(options);
        self
    }

    /// Serves HTTPS (`httpsOptions`). `listen` reads it, so it may be called after `init` too. The adapter must
    /// support it: `listen` fails with `AppError::Listen` otherwise, before any hook runs and before it binds.
    pub fn set_https_options(&mut self, options: HttpsOptions) -> &mut Self {
        self.https = Some(options);
        self
    }

    /// Sets the maximum body size in bytes (the `limit` of the Express body parser). The default is 100 KiB.
    /// Has no effect after `init`. One route can have its own: see [`BODY_LIMIT`](pravel_common::BODY_LIMIT).
    pub fn set_body_limit(&mut self, bytes: usize) -> &mut Self {
        self.warn_if_initialized("set_body_limit");
        self.settings.body_limit = bytes;
        self
    }

    /// Sets how long shutdown waits for running requests. The default is 10 seconds; `None` waits forever,
    /// as NestJS does.
    ///
    /// A connection on which a client has sent only part of a request head does not hold up shutdown: the
    /// server closes it at once. See `set_header_read_timeout` for how long such a client may take otherwise.
    pub fn set_shutdown_timeout(&mut self, timeout: Option<Duration>) -> &mut Self {
        self.shutdown_timeout = timeout;
        self
    }

    /// Sets how long a client may take to send a complete request head (`server.headersTimeout` in Node). The
    /// default is 60 seconds; `None` means no limit. A connection that stays idle between two requests for that
    /// long is closed too. A request whose handler takes longer is not affected. Has no effect after `init`.
    pub fn set_header_read_timeout(&mut self, timeout: Option<Duration>) -> &mut Self {
        self.warn_if_initialized("set_header_read_timeout");
        self.header_read_timeout = timeout;
        self
    }

    /// Sets how many HTTP connections may be open at once (`server.maxConnections` in Node). The default, `None`,
    /// is no limit. Further clients wait in the queue of the operating system until a connection ends; Node closes
    /// them. An upgraded connection, such as a WebSocket, no longer counts. `listen` reads the value, and fails with
    /// `AppError::Listen` when it is 0.
    pub fn set_max_connections(&mut self, limit: Option<usize>) -> &mut Self {
        self.max_connections = limit;
        self
    }

    /// Shuts down gracefully on SIGINT and SIGTERM, from the start of `init` on (`enableShutdownHooks`).
    /// Without it, signals end the process immediately.
    ///
    /// Only `listen` acts on the signals: one that arrives during a direct call to `init` is kept until then.
    /// The default action of a signal is never restored, so an application that enables this must call `listen`.
    /// Signals after the first are ignored; a hook that never ends needs SIGKILL.
    pub fn enable_shutdown_hooks(&mut self) -> &mut Self {
        self.shutdown_on_signals = true;
        self
    }

    /// Adds a server that starts and stops with the application (`connectMicroservice`). `pravel-microservices`
    /// builds `connect_microservice` on it. Has no effect after `init`: the server is dropped.
    ///
    /// Global components of the application do not apply to the handlers of a connected server unless it asks for
    /// them in [`HandlerRegistry::compile`].
    pub fn connect<S: ConnectedServer>(&mut self, server: S) -> &mut Self {
        if self.init_started {
            tracing::warn!("`connect` has no effect after `init`; the server is not served");
            return self;
        }
        exclusive(&mut self.connected).push(Box::new(server));
        self
    }

    /// Calls `f` with the compiled routes during `init`, before the service is built and before any hook. An error of
    /// `f` fails `init`. Has no effect after `init`. NestJS has no counterpart: `SwaggerModule` scans the routes
    /// after `init` instead.
    pub fn on_routes(
        &mut self,
        f: impl FnOnce(&[CompiledRoute]) -> Result<(), AppError> + Send + 'static,
    ) -> &mut Self {
        if self.init_started {
            tracing::warn!("`on_routes` has no effect after `init`; the function is not called");
            return self;
        }
        exclusive(&mut self.on_routes).push(Box::new(f));
        self
    }

    /// Like `listen`, but serves only the connected servers and opens no HTTP port. Fails like `listen`.
    ///
    /// Logs a warning when no server is connected: nothing is then served, and the call waits for a stop request.
    pub async fn serve_connected(mut self) -> Result<(), AppError> {
        if exclusive(&mut self.connected).is_empty() && !self.graph.has_servers() {
            tracing::warn!(
                "`serve_connected` has no server to serve: connect one first, for example with `connect_microservice`"
            );
        }
        self.run(None).await
    }

    /// Returns the adapter for platform-specific settings, or `None` after `init` (`getHttpAdapter`).
    pub fn get_http_adapter_mut(&mut self) -> Option<&mut A> {
        self.adapter.as_mut()
    }

    /// Compiles the routes and runs the init hooks (`init`). Does nothing when already initialized.
    /// Fails on an invalid or duplicate route, when the signal handlers of `enable_shutdown_hooks` cannot be
    /// installed, or when a hook fails.
    ///
    /// Cannot be repeated after any of these failures: later calls return [`AppError::InitFailed`], or
    /// [`AppError::Closed`] after `close`, without running any hook.
    pub async fn init(&mut self) -> Result<(), AppError> {
        if !self.start_init()? {
            return Ok(());
        }
        self.install_signals()?;
        self.initialize(&mut StopRequest::never()).await
    }

    /// Returns the request service for in-process calls (`getHttpServer`). Fails with `NotInitialized` before `init`.
    pub fn get_http_service(&self) -> Result<A::Service, AppError> {
        Ok(self.ready()?.service.clone())
    }

    /// Returns the compiled routes. Fails with `NotInitialized` before `init`.
    pub fn routes(&self) -> Result<&[CompiledRoute], AppError> {
        Ok(&self.ready()?.routes)
    }

    /// Returns a handle that stops `listen` from another task.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        self.shutdown.clone()
    }

    /// Initializes if needed, binds, serves until shutdown, then runs the shutdown hooks (`listen`).
    /// Unlike in NestJS, it returns after shutdown, not once listening.
    /// Fails when initialization, binding or serving fails; hooks still run.
    ///
    /// A signal (see `enable_shutdown_hooks`) or a [`ShutdownHandle`] stops it at any time. During initialization,
    /// the running hook may finish within the shutdown timeout, the other init hooks are skipped and the port is
    /// not bound; that is not an error.
    ///
    /// Shutdown does not wait for upgraded connections, such as WebSockets. They may outlive the shutdown hooks.
    ///
    /// Needs a Tokio runtime with I/O and time enabled, as `#[pravel::main]` and [`run`](crate::run) provide; Tokio panics otherwise.
    /// Do not drop the future to stop the application, because the shutdown hooks would not run.
    pub async fn listen(self, address: impl Into<ListenAddress>) -> Result<(), AppError> {
        self.run(Some(address.into())).await
    }

    /// Runs all shutdown hooks once, for an application that is not listening (`close`).
    /// Returns the first hook error after running every hook. The application cannot be initialized afterwards.
    ///
    /// Dropping the future skips the remaining hooks for good, so do not wrap it in a timeout; put timeouts inside
    /// the hooks.
    pub async fn close(&mut self) -> Result<(), AppError> {
        self.graph.shutdown(None, async {}).await
    }

    /// Returns what a connected server sees of the application, for tests of the registry.
    #[cfg(test)]
    pub(crate) fn registry(&self) -> HandlerRegistry<'_> {
        HandlerRegistry {
            modules: self.graph.modules(),
            globals: &self.globals,
        }
    }

    /// Marks initialization as started. Returns `false` when it is already complete.
    /// Fails with `Closed` after `close`, and with `InitFailed` after an attempt that did not complete.
    fn start_init(&mut self) -> Result<bool, AppError> {
        if self.graph.is_closed() {
            return Err(AppError::Closed);
        }
        if self.ready.is_some() {
            return Ok(false);
        }
        if std::mem::replace(&mut self.init_started, true) {
            return Err(AppError::InitFailed);
        }
        Ok(true)
    }

    /// Replaces the default action of the shutdown signals, if enabled and not done yet.
    /// Fails when the operating system refuses.
    fn install_signals(&mut self) -> Result<(), AppError> {
        if self.shutdown_on_signals && self.signals.is_none() {
            self.signals = Some(Signals::new()?);
        }
        Ok(())
    }

    /// Compiles the routes, builds the service and runs the init hooks. A stop request skips the remaining hooks.
    /// Fails on an invalid or duplicate route, or when a hook fails.
    async fn initialize(&mut self, stop: &mut StopRequest) -> Result<(), AppError> {
        // Servers of modules follow those of `connect`, so that from here on they are all alike.
        let from_modules = self.graph.take_servers();
        exclusive(&mut self.connected).extend(from_modules);
        let modules = self.graph.modules();
        // The order of HY2: HTTP routes, then connected servers, then hooks.
        let compiled = if A::SERVES_HTTP {
            compile_routes(
                modules,
                self.graph.distances(),
                &self.globals,
                &self.settings,
            )?
        } else {
            no_routes(self.settings.body_limit)
        };
        for hook in std::mem::take(exclusive(&mut self.on_routes)) {
            hook(&compiled.routes)?;
        }
        let handlers = HandlerRegistry {
            modules,
            globals: &self.globals,
        };
        for server in exclusive(&mut self.connected) {
            server.register(&handlers)?;
        }
        if A::SERVES_HTTP && exclusive(&mut self.connected).is_empty() {
            warn_unserved_handlers(count_transport_handlers(modules));
        }
        let routes = compiled.routes.clone();
        let adapter = self.adapter.take().ok_or(AppError::InitFailed)?;
        let service = adapter.build(compiled)?;
        for route in &routes {
            // The wording of the NestJS router explorer.
            tracing::info!("Mapped {{{}, {}}} route", route.path(), route.method());
        }
        let hooks = self.graph.run_init_hooks(stop, self.shutdown_timeout);
        hooks.await?;
        self.ready = Some(Ready { service, routes });
        Ok(())
    }

    /// Initializes, starts every server, waits for a stop request and shuts down. Without an address there is no
    /// HTTP. Fails like `listen`.
    async fn run(mut self, address: Option<ListenAddress>) -> Result<(), AppError> {
        if self.graph.is_closed() {
            return Err(AppError::Closed);
        }
        let installed = self.install_signals();
        let mut stop = StopRequest::new(self.signals.take(), self.shutdown.clone());
        let mut servers = Servers::new();
        let prepared = match installed {
            Ok(()) => self.prepare(address, &mut stop, &mut servers).await,
            Err(error) => Err(error),
        };
        let served = match prepared {
            // Returns at once when the stop request came during `prepare`.
            Ok(()) => tokio::select! {
                () = stop.received() => Ok(()),
                result = servers.next_end() => result,
            },
            Err(error) => {
                // A signal may have arrived without being polled: together with the failure of a hook, or during
                // an earlier `init` that failed. Asking makes `signal` return it.
                stop.is_received().await;
                Err(error)
            }
        };
        let timeout = self.shutdown_timeout;
        let mut drained = Ok(());
        let drain = async { drained = servers.drain(timeout).await };
        // Errors of hooks are already logged. A failure to start is returned in preference to them.
        let hooks = self.graph.shutdown(stop.signal(), drain).await;
        served.and(drained).and(hooks)
    }

    /// Does everything `run` needs before serving: initializes, then binds and spawns the HTTP server when there
    /// is an address. Returns early, without binding, when asked to stop meanwhile. Fails when initialization or
    /// binding fails.
    async fn prepare(
        &mut self,
        address: Option<ListenAddress>,
        stop: &mut StopRequest,
        servers: &mut Servers,
    ) -> Result<(), AppError> {
        // The settings of the server are checked before any hook runs or a connected server takes messages.
        let described = address.as_ref().map(ListenAddress::describe);
        let options = ServeOptions {
            header_read_timeout: self.header_read_timeout,
            https: self.https.clone(),
            max_connections: self.max_connections,
        };
        if let Some(described) = &described {
            A::check_serve_options(&options).map_err(|error| AppError::listen(described, error))?;
        }
        if self.start_init()? {
            self.initialize(stop).await?;
        }
        for mut server in std::mem::take(exclusive(&mut self.connected)) {
            server.set_shutdown_timeout(self.shutdown_timeout);
            server.set_serves_https(self.https.is_some());
            let started = tokio::select! {
                biased;
                () = stop.received() => return Ok(()),
                started = server.start(servers.shutdown_signal()) => started?,
            };
            servers.spawn(started);
        }
        let Some(address) = address else {
            return Ok(());
        };
        let described = described.unwrap_or_default();
        let listener = tokio::select! {
            biased;
            () = stop.received() => return Ok(()),
            listener = address.bind() => listener.map_err(|error| AppError::listen(described, error))?,
        };
        if let Ok(address) = listener.local_addr() {
            tracing::info!("listening on {address}");
        }
        let service = self.get_http_service()?;
        servers.spawn(A::serve(
            service,
            listener,
            options,
            servers.shutdown_signal(),
        ));
        Ok(())
    }

    /// Returns the result of `init`, or `NotInitialized`.
    fn ready(&self) -> Result<&Ready<A::Service>, AppError> {
        self.ready.as_ref().ok_or(AppError::NotInitialized)
    }

    /// Logs a warning when a setting is changed too late to matter.
    fn warn_if_initialized(&self, method: &str) {
        if self.init_started {
            tracing::warn!("`{method}` has no effect after `init`");
        }
    }
}

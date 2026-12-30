//! Applications that serve messages (`INestMicroservice`, `connectMicroservice`).

use std::{sync::Arc, time::Duration};

use pravel_common::{BoxFuture, CanActivate, ExceptionFilter, Interceptor, PipeTransform, Value};
use pravel_core::{
    App, AppError, ConnectedServer, Export, Factory, GlobalEnhancers, HandlerRegistry, HttpAdapter,
    Module, NoHttp, RunningServer, ShutdownHandle,
};

use crate::{MessageRouter, Transport, handlers::Binding};

/// The transport, erased: starts it with the router and the shutdown signal.
type StartTransport = Box<
    dyn FnOnce(
            MessageRouter,
            BoxFuture<'static, ()>,
        ) -> BoxFuture<'static, std::io::Result<RunningServer>>
        + Send,
>;

/// A transport and its settings in a hybrid application.
pub struct MicroserviceOptions {
    start: StartTransport,
    /// Where the transport listens, see [`Transport::address`].
    address: Option<String>,
    inherit: bool,
    globals: GlobalEnhancers,
}

impl MicroserviceOptions {
    /// Starts with a transport and no global components.
    pub fn new(transport: impl Transport) -> Self {
        Self {
            address: transport.address(),
            start: Box::new(move |router, shutdown| Box::pin(transport.listen(router, shutdown))),
            inherit: false,
            globals: GlobalEnhancers::default(),
        }
    }

    /// Also applies the application's global components, `app_*` ones included (`inheritAppConfig`).
    /// Default: `false`.
    pub fn inherit_app_config(mut self, inherit: bool) -> Self {
        self.inherit = inherit;
        self
    }

    /// Adds a global guard for this transport only.
    pub fn use_global_guards<G: CanActivate>(mut self, guard: G) -> Self {
        self.globals.use_guards(guard);
        self
    }

    /// Adds a global interceptor for this transport only.
    pub fn use_global_interceptors<I: Interceptor>(mut self, interceptor: I) -> Self {
        self.globals.use_interceptors(interceptor);
        self
    }

    /// Adds a global pipe for this transport only.
    pub fn use_global_pipes<P: PipeTransform<Value, Output = Value>>(mut self, pipe: P) -> Self {
        self.globals.use_pipes(pipe);
        self
    }

    /// Adds a global exception filter for this transport only. It is tried before those added earlier.
    pub fn use_global_filters<F: ExceptionFilter>(mut self, filter: F) -> Self {
        self.globals.use_filters(filter);
        self
    }
}

impl<T: Transport> From<T> for MicroserviceOptions {
    /// Uses the transport with the default settings.
    fn from(transport: T) -> Self {
        Self::new(transport)
    }
}

/// The server a transport becomes inside an application.
struct TransportServer {
    options: MicroserviceOptions,
    /// Set by `register`.
    router: Option<MessageRouter>,
}

impl ConnectedServer for TransportServer {
    /// Builds the pipelines of the handlers and the router. Fails on an invalid handler (rule MP4).
    fn register(&mut self, handlers: &HandlerRegistry<'_>) -> Result<(), AppError> {
        let compiled = handlers.compile::<Binding>(&self.options.globals, self.options.inherit)?;
        self.router = Some(MessageRouter::new(compiled)?);
        Ok(())
    }

    /// Starts the transport. Fails with `Listen` when it cannot bind its address, and with `Io` otherwise.
    fn start(
        self: Box<Self>,
        shutdown: BoxFuture<'static, ()>,
    ) -> BoxFuture<'static, Result<RunningServer, AppError>> {
        Box::pin(async move {
            let Self { options, router } = *self;
            let router = router.ok_or(AppError::Internal(
                "a transport was started before its handlers were registered",
            ))?;
            let address = options.address;
            (options.start)(router, shutdown)
                .await
                .map_err(|error| match address {
                    Some(address) => AppError::listen(address, error),
                    None => AppError::Io(error),
                })
        })
    }
}

/// Sealing for [`ConnectMicroservice`].
mod sealed {
    /// Implemented for every `App`, and for nothing else.
    pub trait Sealed {}

    impl<M: pravel_core::Module, A: pravel_core::HttpAdapter> Sealed for pravel_core::App<M, A> {}
}

/// Adds `connect_microservice` to `App`. Implemented for every `App`; sealed.
pub trait ConnectMicroservice: sealed::Sealed {
    /// Serves messages next to HTTP, starting and stopping with the application (`connectMicroservice`).
    /// Global components of the application, `APP_GUARD` included, do **not** apply to the messages unless
    /// [`MicroserviceOptions::inherit_app_config`] is set. Has no effect after `init`.
    fn connect_microservice(&mut self, options: impl Into<MicroserviceOptions>) -> &mut Self;
}

impl<M: Module, A: HttpAdapter> ConnectMicroservice for App<M, A> {
    /// Connects a server that runs the transport.
    fn connect_microservice(&mut self, options: impl Into<MicroserviceOptions>) -> &mut Self {
        self.connect(TransportServer {
            options: options.into(),
            router: None,
        })
    }
}

/// An application that only serves messages (`INestMicroservice`).
pub struct Microservice<M> {
    app: App<M, NoHttp>,
}

impl<M: Module> Microservice<M> {
    /// Serves messages of `transport` with modules that exist already, as `create_microservice` does after it has
    /// created them. The global components of the application apply to the messages.
    pub fn from_app(mut app: App<M, NoHttp>, transport: impl Transport) -> Self {
        app.connect_microservice(MicroserviceOptions::new(transport).inherit_app_config(true));
        Self { app }
    }

    /// Returns a provider exported by the root module (`get`). Does not compile when it is not exported.
    pub fn get<T: ?Sized>(&self) -> Arc<T>
    where
        M: Export<T>,
    {
        self.app.get()
    }

    /// Adds a global guard after the `app_guard` ones (`useGlobalGuards`). Has no effect after `init`.
    pub fn use_global_guards<G: CanActivate>(&mut self, guard: G) -> &mut Self {
        self.app.use_global_guards(guard);
        self
    }

    /// Adds a global interceptor after the `app_interceptor` ones (`useGlobalInterceptors`).
    /// Has no effect after `init`.
    pub fn use_global_interceptors<I: Interceptor>(&mut self, interceptor: I) -> &mut Self {
        self.app.use_global_interceptors(interceptor);
        self
    }

    /// Adds a global pipe after the `app_pipe` ones (`useGlobalPipes`). Has no effect after `init`.
    pub fn use_global_pipes<P: PipeTransform<Value, Output = Value>>(
        &mut self,
        pipe: P,
    ) -> &mut Self {
        self.app.use_global_pipes(pipe);
        self
    }

    /// Adds a global exception filter, tried before those added earlier (`useGlobalFilters`).
    /// Has no effect after `init`.
    pub fn use_global_filters<F: ExceptionFilter>(&mut self, filter: F) -> &mut Self {
        self.app.use_global_filters(filter);
        self
    }

    /// Sets how long shutdown waits for running messages; `None` waits for ever. The default is 10 seconds.
    pub fn set_shutdown_timeout(&mut self, timeout: Option<Duration>) -> &mut Self {
        self.app.set_shutdown_timeout(timeout);
        self
    }

    /// Makes `SIGINT` and `SIGTERM` shut the application down (`enableShutdownHooks`).
    pub fn enable_shutdown_hooks(&mut self) -> &mut Self {
        self.app.enable_shutdown_hooks();
        self
    }

    /// Registers the handlers and runs the init hooks (`init`). Does nothing when already initialized.
    /// Fails like `App::init`, and on an invalid handler (rule MP4).
    pub async fn init(&mut self) -> Result<(), AppError> {
        self.app.init().await
    }

    /// Returns a handle that stops `listen` from another task.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        self.app.shutdown_handle()
    }

    /// Runs all shutdown hooks once, for an application that is not listening (`close`).
    pub async fn close(&mut self) -> Result<(), AppError> {
        self.app.close().await
    }

    /// Initializes if needed, starts the transport, serves until shutdown, then runs the shutdown hooks (`listen`).
    /// Unlike in NestJS, it returns after shutdown. Fails like `App::listen`.
    pub async fn listen(self) -> Result<(), AppError> {
        self.app.serve_connected().await
    }
}

/// Creates every module and an application that serves messages of `transport` (`NestFactory.createMicroservice`).
/// Runs no lifecycle hook. Fails when a module fails to build, or with `AppError::NotStartedByMain` outside
/// `pravel::run` and `#[pravel::main]`.
pub async fn create_microservice<M: Module>(
    transport: impl Transport,
) -> Result<Microservice<M>, AppError> {
    let app = Factory::create_with_adapter::<M, NoHttp>(NoHttp).await?;
    Ok(Microservice::from_app(app, transport))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pravel_common::{OnApplicationShutdown, Result as PravelResult};
    use pravel_core::{Controller, ControllerBuilder, ModuleBuilder, RouteBuilder};
    use serde_json::json;
    use tokio::{net::TcpListener, time::timeout};

    use super::*;
    use crate::{
        ConnectMicroservice, Pattern, TcpServer, event_pattern, message_pattern,
        testing::{
            Capture, Hooked, Named, Service, log_contains, record, release, take_log, wait_for,
        },
    };

    /// Module and controller whose handlers are declared wrongly in one of several ways.
    struct Bad<const KIND: u8>;

    impl<const KIND: u8> Module for Bad<KIND> {
        type Imports = ();

        /// Creates the module.
        async fn create((): ()) -> PravelResult<Self> {
            Ok(Self)
        }

        /// Declares the controller and a hook that must not run.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(self, ());
            module.on_application_shutdown(self);
        }
    }

    impl<const KIND: u8> OnApplicationShutdown for Bad<KIND> {
        /// Records that a hook ran, which the tests of invalid handlers forbid.
        async fn on_application_shutdown(
            &self,
            _signal: Option<pravel_common::ShutdownSignal>,
        ) -> PravelResult<()> {
            record("hook");
            Ok(())
        }
    }

    impl<const KIND: u8> Controller for Bad<KIND> {
        type Injectables = ();

        /// Declares the handlers of the kind of mistake.
        fn routes((): ()) -> ControllerBuilder<Self> {
            let controller = ControllerBuilder::new("");
            let pattern: Pattern = match KIND {
                0 => Pattern::from("sum"),
                1 => Pattern::from(json!([])),
                2 => Pattern::from(json!(null)),
                3 => Pattern::from(json!(true)),
                4 => Pattern::from(""),
                _ => Pattern::from(json!(5)),
            };
            match KIND {
                0 => controller
                    .route(message_pattern(pattern.clone()).handler(Self::first))
                    .route(message_pattern(pattern).handler(Self::second)),
                // An event and a message may share a pattern, and so may events.
                6 => controller
                    .route(message_pattern("a").handler(Self::first))
                    .route(event_pattern("a").handler(Self::first))
                    .route(event_pattern("a").handler(Self::second)),
                _ => controller.route(message_pattern(pattern).handler(Self::first)),
            }
        }
    }

    impl<const KIND: u8> Bad<KIND> {
        /// Does nothing.
        async fn first(self: Arc<Self>) -> PravelResult<()> {
            Ok(())
        }

        /// Does nothing.
        async fn second(self: Arc<Self>) -> PravelResult<()> {
            Ok(())
        }
    }

    /// Creates the application of `Bad<KIND>` with a transport that never starts, and initializes it.
    async fn init_bad<const KIND: u8>() -> Result<(), AppError> {
        pravel_core::__private::mark_started();
        let (transport, _router) = Capture::new();
        let mut service = create_microservice::<Bad<KIND>>(transport).await.unwrap();
        service.init().await
    }

    /// MP4-a: two message handlers for one route are refused, naming both. MP1: an event handler may share it.
    #[tokio::test]
    async fn mp4_a_duplicate_message_handlers() {
        match init_bad::<0>().await {
            Err(AppError::InvalidHandler {
                handler, reason, ..
            }) => {
                assert_eq!(handler, "Bad::second");
                assert_eq!(
                    reason,
                    "the pattern `sum` is already handled by `Bad::first`"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(take_log().is_empty());
        init_bad::<6>().await.unwrap();
    }

    /// MP4-b: patterns that are neither text nor object are refused before any hook runs; a number is allowed.
    #[tokio::test]
    async fn mp4_b_invalid_patterns() {
        for result in [
            init_bad::<1>().await,
            init_bad::<2>().await,
            init_bad::<3>().await,
            init_bad::<4>().await,
        ] {
            match result {
                Err(AppError::InvalidHandler { reason, .. }) => {
                    assert_eq!(reason, "a pattern is a text or a JSON object");
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(take_log().is_empty());
        init_bad::<5>().await.unwrap();
    }

    /// A transport written with public items only: channels instead of sockets (HY7-a).
    struct Channels {
        requests: tokio::sync::mpsc::Receiver<(
            Value,
            tokio::sync::oneshot::Sender<Result<Value, Value>>,
        )>,
        events: tokio::sync::mpsc::Receiver<(Value, Value)>,
    }

    impl Transport for Channels {
        /// Serves the two channels until shutdown, then answers what it took.
        async fn listen(
            mut self,
            router: MessageRouter,
            shutdown: BoxFuture<'static, ()>,
        ) -> std::io::Result<RunningServer> {
            Ok(Box::pin(async move {
                let mut shutdown = shutdown;
                let mut running = Vec::new();
                loop {
                    tokio::select! {
                        () = &mut shutdown => break,
                        Some((pattern, reply)) = self.requests.recv() => {
                            let router = router.clone();
                            running.push(tokio::spawn(async move {
                                let result = router.request(&pattern, Value::Null, ()).await;
                                let _ = reply.send(result);
                            }));
                        }
                        Some((pattern, data)) = self.events.recv() => {
                            let router = router.clone();
                            running.push(tokio::spawn(async move {
                                router.event(&pattern, data, ()).await;
                            }));
                        }
                    }
                }
                for task in running {
                    let _ = task.await;
                }
                Ok(())
            }))
        }
    }

    /// HY7-a: a transport outside the crate works with public items, and `patterns` lists what it should subscribe to.
    #[tokio::test]
    async fn hy7_a_a_transport_of_public_items() {
        pravel_core::__private::mark_started();
        let (request_sender, requests) = tokio::sync::mpsc::channel(4);
        let (event_sender, events) = tokio::sync::mpsc::channel(4);
        let service = create_microservice::<Service>(Channels { requests, events })
            .await
            .unwrap();
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());
        let (reply, answer) = tokio::sync::oneshot::channel();
        request_sender.send((json!("sum"), reply)).await.unwrap();
        // `sum` of a null payload does not fit its type: the error of RX2, not a text of the handler.
        let answer = timeout(Duration::from_secs(5), answer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            answer,
            Err(json!({"status": "error", "message": "Internal server error"}))
        );
        let (reply, answer) = tokio::sync::oneshot::channel();
        request_sender
            .send((json!("rpc_text"), reply))
            .await
            .unwrap();
        let answer = timeout(Duration::from_secs(5), answer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(answer, Err(json!({"status": "error", "message": "custom"})));
        event_sender
            .send((json!("seen"), json!({"id": 3})))
            .await
            .unwrap();
        wait_for("seen 3").await;
        handle.shutdown();
        timeout(Duration::from_secs(5), serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    /// Declares the routes of a hybrid application for the order of the global guards.
    async fn order_of_guards(
        configure: impl FnOnce(&mut App<Hooked, NoHttp>) + Send,
    ) -> Vec<String> {
        pravel_core::__private::mark_started();
        let (transport, router) = Capture::new();
        let mut app = Factory::create_with_adapter::<Hooked, NoHttp>(NoHttp)
            .await
            .unwrap();
        app.use_global_guards(Named("app"));
        configure(&mut app);
        app.connect_microservice(
            MicroserviceOptions::new(transport)
                .inherit_app_config(false)
                .use_global_guards(Named("options")),
        );
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        let router = router.await.unwrap();
        take_log();
        router
            .request(&json!("fast"), Value::Null, ())
            .await
            .unwrap();
        let events = take_log();
        handle.shutdown();
        serving.await.unwrap().unwrap();
        events
    }

    /// HY3-a: in a hybrid application the guards of the application do not protect messages.
    #[tokio::test]
    async fn hy3_a_application_components_do_not_reach_messages() {
        let events = order_of_guards(|_| {}).await;
        assert_eq!(events, ["guard options", "fast"]);
    }

    /// HY3-d: a standalone microservice runs `app_guard` before `use_global_guards`.
    #[tokio::test]
    async fn hy3_d_a_microservice_inherits_the_application() {
        pravel_core::__private::mark_started();
        let (transport, router) = Capture::new();
        let mut service = create_microservice::<Hooked>(transport).await.unwrap();
        service.use_global_guards(Named("global"));
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());
        let router = router.await.unwrap();
        take_log();
        router
            .request(&json!("fast"), Value::Null, ())
            .await
            .unwrap();
        assert_eq!(take_log(), ["guard app_guard", "guard global", "fast"]);
        handle.shutdown();
        serving.await.unwrap().unwrap();
    }

    /// HY4-a: on shutdown the running request finishes and its answer is delivered, and only then does
    /// `on_application_shutdown` run, once.
    #[tokio::test]
    async fn hy4_a_shutdown_waits_for_running_messages() {
        pravel_core::__private::mark_started();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let service = create_microservice::<Hooked>(TcpServer::from_listener(listener))
            .await
            .unwrap();
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let request = json!({"pattern": "slow", "data": null, "id": "1"}).to_string();
        let frame = format!("{}#{request}", request.len());
        tokio::io::AsyncWriteExt::write_all(&mut stream, frame.as_bytes())
            .await
            .unwrap();
        wait_for("slow start").await;
        handle.shutdown();
        wait_for("before shutdown").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!log_contains("shutdown"));
        assert!(!serving.is_finished());
        release(1);
        let mut answer = Vec::new();
        timeout(
            Duration::from_secs(5),
            tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut answer),
        )
        .await
        .unwrap()
        .unwrap();
        let answer = String::from_utf8(answer).unwrap();
        assert!(answer.contains(r#""response":1"#), "{answer}");
        timeout(Duration::from_secs(5), serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let events = take_log();
        assert_eq!(
            events,
            [
                "bootstrap",
                "guard app_guard",
                "slow start",
                "before shutdown",
                "slow end",
                "shutdown"
            ]
        );
    }

    /// HY5-a: a transport whose running future fails ends the application with its error, and the hooks run.
    #[tokio::test]
    async fn hy5_a_a_failing_transport_ends_the_application() {
        /// Starts and then fails.
        struct Failing;

        impl Transport for Failing {
            /// Returns a running future that fails.
            async fn listen(
                self,
                _router: MessageRouter,
                _shutdown: BoxFuture<'static, ()>,
            ) -> std::io::Result<RunningServer> {
                Ok(Box::pin(async {
                    Err(std::io::Error::other("server failed"))
                }))
            }
        }

        pravel_core::__private::mark_started();
        let service = create_microservice::<Hooked>(Failing).await.unwrap();
        let error = service.listen().await.unwrap_err();
        assert!(matches!(error, AppError::Io(_)), "{error}");
        assert!(take_log().contains(&"shutdown".to_owned()));
    }

    /// HY6-b: a stop request while the transport is still starting ends `listen` with `Ok`, and the hooks run.
    #[tokio::test]
    async fn hy6_b_a_stop_request_while_starting() {
        pravel_core::__private::mark_started();
        /// Never becomes ready.
        struct Never;

        impl Transport for Never {
            /// Waits for ever.
            async fn listen(
                self,
                _router: MessageRouter,
                _shutdown: BoxFuture<'static, ()>,
            ) -> std::io::Result<RunningServer> {
                std::future::pending().await
            }
        }

        let service = create_microservice::<Hooked>(Never).await.unwrap();
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());
        wait_for("bootstrap").await;
        handle.shutdown();
        timeout(Duration::from_secs(5), serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(take_log().contains(&"shutdown".to_owned()));
    }

    /// A microservice can be shared between tasks.
    #[test]
    fn a_microservice_is_sync() {
        /// Compiles only for `Sync` types.
        fn sync<T: Sync + Send>() {}
        sync::<Microservice<Hooked>>();
    }

    /// HY1-b: a port in use is a `Listen` error that names the address, and the hooks ran once.
    #[tokio::test]
    async fn hy1_b_a_port_in_use() {
        pravel_core::__private::mark_started();
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let service = create_microservice::<Hooked>(TcpServer::new("127.0.0.1", port))
            .await
            .unwrap();
        let error = service.listen().await.unwrap_err();
        assert!(
            matches!(&error, AppError::Listen { address, .. } if *address == format!("tcp://127.0.0.1:{port}")),
            "{error}"
        );
        let shutdowns = take_log()
            .iter()
            .filter(|event| *event == "shutdown")
            .count();
        assert_eq!(shutdowns, 1);
    }

    /// `RouteBuilder` of HTTP and message handlers share a controller: only the messages are served here (MP8-b).
    #[tokio::test]
    async fn mp8_b_http_routes_are_ignored() {
        pravel_core::__private::mark_started();
        /// One controller with a message handler and an HTTP route.
        struct Mixed;

        impl Module for Mixed {
            type Imports = ();

            /// Creates the module.
            async fn create((): ()) -> PravelResult<Self> {
                Ok(Self)
            }

            /// Declares the controller.
            fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                module.controller(self, ());
            }
        }

        impl Controller for Mixed {
            type Injectables = ();

            /// Declares both kinds.
            fn routes((): ()) -> ControllerBuilder<Self> {
                ControllerBuilder::new("mixed")
                    .route(message_pattern("m").handler(Self::answer))
                    .route(RouteBuilder::get("h").handler(Self::answer))
            }
        }

        impl Mixed {
            /// Answers.
            async fn answer(self: Arc<Self>) -> PravelResult<i64> {
                Ok(1)
            }
        }

        let (transport, router) = Capture::new();
        let service = create_microservice::<Mixed>(transport).await.unwrap();
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());
        let router = router.await.unwrap();
        assert_eq!(
            router.request(&json!("m"), Value::Null, ()).await,
            Ok(json!(1))
        );
        assert_eq!(router.patterns().count(), 1);
        handle.shutdown();
        serving.await.unwrap().unwrap();
    }
}

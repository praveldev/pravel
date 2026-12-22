//! Servers for other transports that share the lifecycle of an application.

use std::sync::Arc;

use pravel_common::{
    BoxFuture, CanActivate, ExceptionFilter, Interceptor, PipeTransform, StatusCode, Value,
};
use tokio::net::TcpListener;

use crate::{
    AppError, HttpAdapter, HttpRoutes, ModuleBuilder, NotFoundHandler, Pipeline, ServeOptions,
    compiler::check_contexts, pipeline::Enhancers, route::Trigger,
};

/// A running server. Resolves when it has stopped accepting and every running message is done.
pub type RunningServer = BoxFuture<'static, std::io::Result<()>>;

/// A server for another transport that shares the lifecycle of an application (a connected microservice).
pub trait ConnectedServer: Send + 'static {
    /// Takes its handlers. Called once by `init`, before any lifecycle hook. Fails on an invalid handler.
    fn register(&mut self, handlers: &HandlerRegistry<'_>) -> Result<(), AppError>;

    /// Tells the server how long the application waits for it to stop (`set_shutdown_timeout`); `None` waits for
    /// ever. Called once, just before `start`, with the timeout the application has at that moment. The default
    /// does nothing, so a server that has its own limits is unchanged.
    fn set_shutdown_timeout(&mut self, timeout: Option<std::time::Duration>) {
        let _ = timeout;
    }

    /// Tells the server whether the application serves HTTPS itself (`set_https_options`), for one that must know
    /// the scheme clients reach it by, such as an origin check. Called just before `start`, like
    /// `set_shutdown_timeout`. The default does nothing. It is `false` behind a proxy that ends TLS: the
    /// application cannot know.
    fn set_serves_https(&mut self, https: bool) {
        let _ = https;
    }

    /// Starts accepting messages. Called after the init hooks. The outer future resolves once the server is ready;
    /// it is dropped when the application is asked to stop meanwhile. Fails when the server cannot start.
    /// The inner future serves until `shutdown` resolves, then waits for running messages.
    fn start(
        self: Box<Self>,
        shutdown: BoxFuture<'static, ()>,
    ) -> BoxFuture<'static, Result<RunningServer, AppError>>;
}

/// The handlers of an application that do not serve HTTP.
pub struct HandlerRegistry<'a> {
    pub(crate) modules: &'a [ModuleBuilder],
    /// Global components added to the application itself (`use_global_*`).
    pub(crate) globals: &'a Enhancers,
}

impl HandlerRegistry<'_> {
    /// Builds the pipeline of every handler whose binding is a `B`, in the order of modules and declarations.
    ///
    /// The global components of a handler are, from the first to run: with `inherit`, the `app_*` ones of the
    /// modules and the `use_global_*` ones of the application; then those of `globals`. Controller and method
    /// components follow as for HTTP.
    ///
    /// Fails with `InvalidHandler` when an argument reads another kind of context than the handler gets.
    pub fn compile<B: Send + Sync + 'static>(
        &self,
        globals: &GlobalEnhancers,
        inherit: bool,
    ) -> Result<Vec<CompiledHandler<B>>, AppError> {
        let mut levels: Vec<&Enhancers> = Vec::new();
        if inherit {
            levels.extend(self.modules.iter().map(|module| &module.globals));
            levels.push(self.globals);
        }
        levels.push(&globals.enhancers);
        let global = Enhancers::merge(&levels);

        let mut handlers = Vec::new();
        for controller in self.modules.iter().flat_map(|module| &module.controllers) {
            for route in &controller.routes {
                let parts = &route.parts;
                let Trigger::Transport { context, binding } = &parts.trigger else {
                    continue;
                };
                // A binding of another type belongs to another transport.
                let Ok(binding) = binding.clone().downcast::<B>() else {
                    continue;
                };
                check_contexts(controller, parts, *context)?;
                let pipeline = Arc::new(Pipeline::new(
                    &[&global, &controller.enhancers, &parts.enhancers],
                    route.endpoint.clone(),
                    parts.handler.clone(),
                    controller.class.clone(),
                    StatusCode::OK,
                ));
                handlers.push(CompiledHandler {
                    binding,
                    pipeline,
                    name: format!("{}::{}", controller.class.name(), parts.handler.name()),
                });
            }
        }
        Ok(handlers)
    }
}

/// One handler of another transport.
pub struct CompiledHandler<B> {
    binding: Arc<B>,
    pipeline: Arc<Pipeline>,
    name: String,
}

impl<B> CompiledHandler<B> {
    /// Returns the binding given to `RouteBuilder::for_transport`.
    pub fn binding(&self) -> &B {
        &self.binding
    }

    /// Returns the chain to run.
    pub fn pipeline(&self) -> &Arc<Pipeline> {
        &self.pipeline
    }

    /// Returns `Controller::method`, for error messages.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Global components of one connected server.
#[derive(Default)]
pub struct GlobalEnhancers {
    enhancers: Enhancers,
}

impl GlobalEnhancers {
    /// Adds a guard (`useGlobalGuards`).
    pub fn use_guards<G: CanActivate>(&mut self, guard: G) {
        self.enhancers.add_guard(guard);
    }

    /// Adds an interceptor (`useGlobalInterceptors`).
    pub fn use_interceptors<I: Interceptor>(&mut self, interceptor: I) {
        self.enhancers.add_interceptor(interceptor);
    }

    /// Adds a pipe (`useGlobalPipes`).
    pub fn use_pipes<P: PipeTransform<Value, Output = Value>>(&mut self, pipe: P) {
        self.enhancers.add_pipe(pipe);
    }

    /// Adds an exception filter, which is tried before those added earlier (`useGlobalFilters`).
    pub fn use_filters<F: ExceptionFilter>(&mut self, filter: F) {
        self.enhancers.add_filter(filter);
    }
}

/// Counts the routes of other transports in the modules.
pub(crate) fn count_transport_handlers(modules: &[ModuleBuilder]) -> usize {
    let routes = modules
        .iter()
        .flat_map(|module| &module.controllers)
        .flat_map(|controller| &controller.routes);
    routes
        .filter(|route| matches!(route.parts.trigger, Trigger::Transport { .. }))
        .count()
}

/// Adapter of an application that serves no HTTP. Its HTTP routes are not compiled.
pub struct NoHttp;

impl HttpAdapter for NoHttp {
    const SERVES_HTTP: bool = false;
    type Service = ();

    /// Builds nothing.
    fn build(self, _routes: HttpRoutes) -> Result<(), AppError> {
        Ok(())
    }

    /// Refuses HTTPS, because nothing is served over HTTP, with the text of the adapters that lack the feature.
    fn check_serve_options(options: &ServeOptions) -> std::io::Result<()> {
        match options.https {
            Some(_) => Err(std::io::Error::other(
                "HTTPS needs the `tls` feature of pravel-platform-axum",
            )),
            None => Ok(()),
        }
    }

    /// Waits for the shutdown. Never called without an address.
    async fn serve(
        _service: (),
        _listener: TcpListener,
        _options: ServeOptions,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<()> {
        shutdown.await;
        Ok(())
    }
}

/// Routes of an adapter that serves no HTTP.
pub(crate) fn no_routes(body_limit: usize) -> HttpRoutes {
    HttpRoutes {
        routes: Vec::new(),
        not_found: Arc::new(NotFoundHandler {
            filters: Box::new([]),
        }),
        body_limit,
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, marker::PhantomData, time::Duration};

    use pravel_common::{
        ArgumentsHost, ContextType, ExecutionContext, OnApplicationBootstrap,
        OnApplicationShutdown, Result, RpcMessage, ShutdownSignal,
    };

    use super::*;
    use crate::{
        Controller, ControllerBuilder, Factory, Module, ModuleBuilder, RouteBuilder, body,
        custom_typed, payload,
    };

    thread_local! {
        /// What happened in the current test. Each test runs on its own thread.
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// Appends an event to the log of the current test.
    fn record(event: impl Into<String>) {
        LOG.with_borrow_mut(|log| log.push(event.into()));
    }

    /// Returns the events so far and clears the log.
    fn take_log() -> Vec<String> {
        LOG.take()
    }

    /// Binding of a test transport.
    #[derive(Debug, PartialEq)]
    struct Pat(&'static str);

    /// Binding of another test transport.
    #[derive(Debug, PartialEq)]
    struct Other(u8);

    /// Describes what the test module declares.
    trait Plan: Send + Sync + 'static {
        /// Declares the routes of the controller.
        fn routes() -> ControllerBuilder<Probe<Self>>
        where
            Self: Sized;

        /// Declares global components of the module.
        fn configure(module: &mut ModuleBuilder) {
            let _ = module;
        }
    }

    /// Module and controller in one, whose content comes from the plan `P`.
    struct Probe<P>(PhantomData<fn() -> P>);

    impl<P: Plan> Module for Probe<P> {
        type Imports = ();

        /// Creates the module.
        async fn create((): ()) -> Result<Self> {
            Ok(Self(PhantomData))
        }

        /// Declares the controller, the plan's globals and two hooks.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(self, ());
            P::configure(module);
            module.on_application_bootstrap(self);
            module.on_application_shutdown(self);
        }
    }

    impl<P: Plan> OnApplicationBootstrap for Probe<P> {
        /// Records the hook.
        async fn on_application_bootstrap(&self) -> Result<()> {
            record("bootstrap");
            Ok(())
        }
    }

    impl<P: Plan> OnApplicationShutdown for Probe<P> {
        /// Records the hook.
        async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
            record("shutdown");
            Ok(())
        }
    }

    impl<P: Plan> Controller for Probe<P> {
        type Injectables = ();

        /// Takes the routes from the plan.
        fn routes((): ()) -> ControllerBuilder<Self> {
            P::routes()
        }
    }

    impl<P: Plan> Probe<P> {
        /// Records the call and answers nothing.
        async fn run(self: Arc<Self>) -> Result<()> {
            record("handler");
            Ok(())
        }
    }

    /// Guard that records its name and allows.
    struct Named(&'static str);

    impl CanActivate for Named {
        /// Records the name and allows.
        async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
            record(format!("guard {}", self.0));
            Ok(true)
        }
    }

    /// HTTP adapter without HTTP library, which serves until shutdown.
    struct TestHttp;

    impl HttpAdapter for TestHttp {
        type Service = ();

        /// Builds nothing.
        fn build(self, _routes: HttpRoutes) -> Result<(), AppError> {
            Ok(())
        }

        /// Waits for the shutdown.
        async fn serve(
            _service: (),
            _listener: TcpListener,
            _options: ServeOptions,
            shutdown: BoxFuture<'static, ()>,
        ) -> std::io::Result<()> {
            shutdown.await;
            Ok(())
        }
    }

    /// Two handlers for `Pat`, one for `Other`, and one HTTP route, with guards at every level.
    struct Levels;

    impl Plan for Levels {
        /// Declares the routes.
        fn routes() -> ControllerBuilder<Probe<Self>> {
            let first = RouteBuilder::for_transport(ContextType::Rpc, Pat("first"))
                .use_guards(Named("method"))
                .handler(Probe::<Self>::run);
            ControllerBuilder::new("c")
                .use_guards(Named("controller"))
                .route(first)
                .route(RouteBuilder::get("health").handler(Probe::<Self>::run))
                .route(
                    RouteBuilder::for_transport(ContextType::Custom("ws"), Other(1))
                        .handler(Probe::<Self>::run),
                )
                .route(
                    RouteBuilder::for_transport(ContextType::Rpc, Pat("second"))
                        .handler(Probe::<Self>::run),
                )
        }

        /// Declares an `app_guard`.
        fn configure(module: &mut ModuleBuilder) {
            module.app_guard(Named("app_guard"));
        }
    }

    /// Creates an application for the plan `P` that serves no HTTP.
    async fn microservice<P: Plan>() -> crate::App<Probe<P>, NoHttp> {
        Factory::create_with_adapter(NoHttp).await.unwrap()
    }

    /// Runs the first handler of `compile::<Pat>` and returns the events.
    async fn run_first(handlers: &[CompiledHandler<Pat>]) -> Vec<String> {
        let host = ArgumentsHost::rpc(RpcMessage::new("first", Value::Null));
        handlers[0].pipeline().dispatch(host).await.unwrap();
        take_log()
    }

    /// Compiles the handlers of `Pat` for the plan `Levels` with the given options.
    async fn compile_levels(inherit: bool) -> Vec<CompiledHandler<Pat>> {
        let mut app = microservice::<Levels>().await;
        app.use_global_guards(Named("app"));
        let mut options = GlobalEnhancers::default();
        options.use_guards(Named("options"));
        let handlers = app.registry();
        handlers.compile::<Pat>(&options, inherit).unwrap()
    }

    /// Handlers come in declaration order, only those of the requested binding, with `Controller::method` names.
    #[tokio::test]
    async fn compile_selects_by_binding_in_declaration_order() {
        let handlers = compile_levels(false).await;
        let bindings: Vec<_> = handlers.iter().map(|handler| handler.binding()).collect();
        assert_eq!(bindings, [&Pat("first"), &Pat("second")]);
        assert_eq!(handlers[0].name(), "Probe::run");
        let app = microservice::<Levels>().await;
        let registry = app.registry();
        let others = registry
            .compile::<Other>(&GlobalEnhancers::default(), false)
            .unwrap();
        assert_eq!(others.len(), 1);
        assert_eq!(count_transport_handlers(app.registry().modules), 3);
        assert!(
            registry
                .compile::<u64>(&GlobalEnhancers::default(), true)
                .unwrap()
                .is_empty()
        );
    }

    /// HY3, connected: only the components of the options, then controller and method.
    #[tokio::test]
    async fn hy3_connected_server_ignores_application_components() {
        let handlers = compile_levels(false).await;
        let events = run_first(&handlers).await;
        assert_eq!(
            events,
            [
                "guard options",
                "guard controller",
                "guard method",
                "handler"
            ]
        );
    }

    /// HY3, inheriting: `app_*`, the application, the options, controller and method.
    #[tokio::test]
    async fn hy3_inheriting_server_gets_application_components_first() {
        let handlers = compile_levels(true).await;
        let events = run_first(&handlers).await;
        assert_eq!(
            events,
            [
                "guard app_guard",
                "guard app",
                "guard options",
                "guard controller",
                "guard method",
                "handler"
            ]
        );
    }

    /// The handler pipeline runs in an RPC context: a rejecting guard of the options gives RX4.
    #[tokio::test]
    async fn compiled_handlers_report_rx4() {
        /// Guard that rejects.
        struct Deny;

        impl CanActivate for Deny {
            /// Rejects.
            async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
                Ok(false)
            }
        }

        let app = microservice::<Levels>().await;
        let registry = app.registry();
        let mut options = GlobalEnhancers::default();
        options.use_guards(Deny);
        let handlers = registry.compile::<Pat>(&options, false).unwrap();
        let host = ArgumentsHost::rpc(RpcMessage::new("first", Value::Null));
        let error = handlers[0].pipeline().dispatch(host).await.unwrap_err();
        assert_eq!(error.to_string(), "Forbidden resource");
        assert!(
            error
                .downcast_ref::<pravel_common::RpcException>()
                .is_some()
        );
    }

    /// Plan with one route whose argument reads the given kind of context.
    struct Mismatch<const KIND: u8>;

    impl<const KIND: u8> Plan for Mismatch<KIND> {
        /// Declares a message handler reading `body()` (0), a custom handler reading `payload()` (1), a message
        /// handler with a source that names no kind (2), or an HTTP route reading `payload()` (3).
        fn routes() -> ControllerBuilder<Probe<Self>> {
            let controller = ControllerBuilder::new("c");
            let anywhere = custom_typed(|_| Ok(1_u8));
            match KIND {
                0 => controller.route(
                    RouteBuilder::for_transport(ContextType::Rpc, Pat("a"))
                        .params((body(),))
                        .handler(|probe: Arc<Probe<Self>>, _: pravel_common::Value| probe.run()),
                ),
                1 => controller.route(
                    RouteBuilder::for_transport(ContextType::Custom("ws"), Pat("a"))
                        .params((payload(),))
                        .handler(|probe: Arc<Probe<Self>>, _: pravel_common::Value| probe.run()),
                ),
                2 => controller
                    .route(
                        RouteBuilder::for_transport(ContextType::Rpc, Pat("a"))
                            .params((anywhere,))
                            .handler(|probe: Arc<Probe<Self>>, _: u8| probe.run()),
                    )
                    .route(
                        RouteBuilder::get("x")
                            .params((custom_typed(|_| Ok(1_u8)),))
                            .handler(|probe: Arc<Probe<Self>>, _: u8| probe.run()),
                    ),
                _ => controller.route(
                    RouteBuilder::get("x")
                        .params((payload(),))
                        .handler(|probe: Arc<Probe<Self>>, _: pravel_common::Value| probe.run()),
                ),
            }
        }
    }

    /// Reason of the `InvalidHandler` error `init` or `compile` gave.
    fn invalid(error: Option<AppError>) -> (String, String) {
        match error {
            Some(AppError::InvalidHandler { handler, reason }) => (handler, reason),
            other => panic!("expected InvalidHandler, got {other:?}"),
        }
    }

    /// MP4-c: an argument of the wrong kind fails the compilation of a message handler, with the names.
    #[tokio::test]
    async fn mp4_c_wrong_context_on_a_transport_handler() {
        for (error, read, runs) in [
            (compile_error::<Mismatch<0>>().await, "Http", "Rpc"),
            (
                compile_error::<Mismatch<1>>().await,
                "Rpc",
                "Custom(\"ws\")",
            ),
        ] {
            let (handler, reason) = invalid(error);
            assert_eq!(handler, "Probe::{{closure}}");
            let expected = format!(
                "an argument reads a context of type {read}, but the handler runs in one of type {runs}"
            );
            assert_eq!(reason, expected);
        }
    }

    /// Compiles the handlers of `Pat` and returns the error, if any.
    async fn compile_error<P: Plan>() -> Option<AppError> {
        let app = microservice::<P>().await;
        let registry = app.registry();
        registry
            .compile::<Pat>(&GlobalEnhancers::default(), false)
            .err()
    }

    /// MP4-c: a payload argument on an HTTP route fails `init` before any hook, and `NoHttp` does not check it.
    #[tokio::test]
    async fn mp4_c_wrong_context_on_an_http_route() {
        let mut app = Factory::create_with_adapter::<Probe<Mismatch<3>>, _>(TestHttp)
            .await
            .unwrap();
        let (_, reason) = invalid(app.init().await.err());
        assert!(reason.contains("reads a context of type Rpc"), "{reason}");
        assert!(reason.ends_with("one of type Http"), "{reason}");
        assert!(take_log().is_empty());

        let mut app = microservice::<Mismatch<3>>().await;
        app.init().await.unwrap();
        assert_eq!(take_log(), ["bootstrap"]);
    }

    /// MP4-d: a source that names no kind is accepted on both kinds of route.
    #[tokio::test]
    async fn mp4_d_sources_without_a_kind_are_accepted() {
        assert!(compile_error::<Mismatch<2>>().await.is_none());
        let mut app = Factory::create_with_adapter::<Probe<Mismatch<2>>, _>(TestHttp)
            .await
            .unwrap();
        app.init().await.unwrap();
        assert_eq!(app.routes().unwrap().len(), 1);
    }

    /// Server of the tests: records what happens, optionally fails to start or to run.
    struct Fake {
        name: &'static str,
        fail_start: bool,
        fail_running: bool,
        check: bool,
        /// Whether to record the shutdown timeout it is told.
        record_timeout: bool,
    }

    impl Fake {
        /// Creates a server that starts and runs until shutdown.
        fn new(name: &'static str) -> Self {
            Self {
                name,
                fail_start: false,
                fail_running: false,
                check: true,
                record_timeout: false,
            }
        }
    }

    impl ConnectedServer for Fake {
        /// Records its registration with the number of handlers it found.
        fn register(&mut self, handlers: &HandlerRegistry<'_>) -> Result<(), AppError> {
            if !self.check {
                return Ok(());
            }
            let found = handlers.compile::<Pat>(&GlobalEnhancers::default(), false)?;
            record(format!("register {} {}", self.name, found.len()));
            Ok(())
        }

        /// Records the timeout when asked to.
        fn set_shutdown_timeout(&mut self, timeout: Option<std::time::Duration>) {
            if self.record_timeout {
                record(format!("timeout {} {timeout:?}", self.name));
            }
        }

        /// Records what it was told about HTTPS when it records the timeout.
        fn set_serves_https(&mut self, https: bool) {
            if self.record_timeout {
                record(format!("https {} {https}", self.name));
            }
        }

        /// Records the start, then serves until shutdown.
        fn start(
            self: Box<Self>,
            shutdown: BoxFuture<'static, ()>,
        ) -> BoxFuture<'static, Result<RunningServer, AppError>> {
            Box::pin(async move {
                record(format!("start {}", self.name));
                if self.fail_start {
                    return Err(AppError::Internal("start failed"));
                }
                let running: RunningServer = Box::pin(async move {
                    if self.fail_running {
                        return Err(std::io::Error::other("server failed"));
                    }
                    shutdown.await;
                    record(format!("stopped {}", self.name));
                    Ok(())
                });
                Ok(running)
            })
        }
    }

    /// Waits until the log has the event, at most five seconds.
    async fn wait_for(event: &str) {
        let seen = async {
            while !LOG.with_borrow(|log| log.iter().any(|logged| logged == event)) {
                tokio::task::yield_now().await;
            }
        };
        assert!(
            tokio::time::timeout(Duration::from_secs(5), seen)
                .await
                .is_ok(),
            "{event} never happened"
        );
    }

    /// HY1, HY2, HY4, HY6: handlers are registered before the hooks, servers start in the order of `connect`
    /// after them, and shutdown stops all of them before `on_application_shutdown`.
    #[tokio::test]
    async fn hy1_serve_connected_starts_in_order_and_stops_before_the_hooks() {
        let mut app = microservice::<Levels>().await;
        app.connect(Fake::new("a")).connect(Fake::new("b"));
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        wait_for("start b").await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        let events = take_log();
        let expected = [
            "register a 2",
            "register b 2",
            "bootstrap",
            "start a",
            "start b",
        ];
        assert_eq!(events[..5], expected);
        let rest = &events[5..];
        assert_eq!(rest.len(), 3);
        assert_eq!(rest[2], "shutdown");
        assert!(rest.contains(&"stopped a".to_owned()));
        assert!(rest.contains(&"stopped b".to_owned()));
    }

    /// A server is told the shutdown timeout of the application, as it is when it starts, before `start`.
    #[tokio::test]
    async fn a_server_is_told_the_shutdown_timeout_before_it_starts() {
        let mut app = microservice::<Levels>().await;
        app.set_shutdown_timeout(Some(std::time::Duration::from_secs(3)));
        let told = Fake {
            record_timeout: true,
            ..Fake::new("a")
        };
        app.connect(told);
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        wait_for("start a").await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        let events = take_log();
        let told = events
            .iter()
            .position(|event| event == "timeout a Some(3s)");
        let started = events.iter().position(|event| event == "start a");
        assert!(told.is_some() && told < started, "{events:?}");
    }

    /// A server is told whether the application serves HTTPS, before `start`.
    #[tokio::test]
    async fn a_server_is_told_whether_the_application_serves_https() {
        for (https, expected) in [(false, "https a false"), (true, "https a true")] {
            let mut app = microservice::<Levels>().await;
            if https {
                app.set_https_options(crate::HttpsOptions::from_pem("cert", "key"));
            }
            app.connect(Fake {
                record_timeout: true,
                ..Fake::new("a")
            });
            let handle = app.shutdown_handle();
            let serving = tokio::spawn(app.serve_connected());
            wait_for("start a").await;
            handle.shutdown();
            serving.await.unwrap().unwrap();
            let events = take_log();
            let told = events.iter().position(|event| event == expected);
            let started = events.iter().position(|event| event == "start a");
            assert!(told.is_some() && told < started, "{events:?}");
        }
    }

    /// HY1: when a server cannot start, those started are stopped, the hooks run and the error is returned.
    #[tokio::test]
    async fn hy1_failed_start_stops_the_others() {
        let mut app = microservice::<Levels>().await;
        let failing = Fake {
            fail_start: true,
            ..Fake::new("b")
        };
        app.connect(Fake::new("a")).connect(failing);
        let error = app.serve_connected().await.unwrap_err();
        assert!(matches!(error, AppError::Internal("start failed")));
        let events = take_log();
        assert!(
            events.ends_with(&["stopped a".to_owned(), "shutdown".to_owned()]),
            "{events:?}"
        );
        assert!(events.contains(&"start b".to_owned()));
    }

    /// HY5: a server that fails while running shuts the application down and `serve_connected` returns the error.
    #[tokio::test]
    async fn hy5_failing_server_ends_the_application() {
        let mut app = microservice::<Levels>().await;
        let failing = Fake {
            fail_running: true,
            ..Fake::new("a")
        };
        app.connect(failing).connect(Fake::new("b"));
        let error = app.serve_connected().await.unwrap_err();
        assert!(matches!(error, AppError::Io(_)), "{error}");
        let events = take_log();
        assert!(events.contains(&"stopped b".to_owned()));
        assert_eq!(events.last().map(String::as_str), Some("shutdown"));
    }

    /// HY2: an invalid handler is found by `init`, which runs no hook and starts nothing.
    #[tokio::test]
    async fn hy2_invalid_handler_fails_init_before_the_hooks() {
        let mut app = microservice::<Mismatch<0>>().await;
        app.connect(Fake::new("a"));
        let error = app.init().await.unwrap_err();
        assert!(matches!(error, AppError::InvalidHandler { .. }));
        assert!(take_log().is_empty());
    }

    /// HY2: HTTP routes are checked before connected servers register.
    #[tokio::test]
    async fn hy2_http_routes_come_before_connected_servers() {
        let mut app = Factory::create_with_adapter::<Probe<Mismatch<3>>, _>(TestHttp)
            .await
            .unwrap();
        app.connect(Fake::new("a"));
        let error = app.init().await.unwrap_err();
        assert!(error.to_string().contains("reads a context of type Rpc"));
        assert!(take_log().is_empty());
    }

    /// `serve_connected` without a connected server logs a warning and still stops on request.
    #[tokio::test]
    async fn serve_connected_without_a_server_warns() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let app = microservice::<Levels>().await;
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        wait_for("bootstrap").await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        let warnings: Vec<_> = captured
            .events()
            .into_iter()
            .filter(|(level, text)| *level == tracing::Level::WARN && text.contains("no server"))
            .collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    /// Plan whose module connects two servers from `configure`, as `ScheduleModule` does.
    struct Connecting;

    impl Plan for Connecting {
        /// Declares one message handler.
        fn routes() -> ControllerBuilder<Probe<Self>> {
            ControllerBuilder::new("c").route(
                RouteBuilder::for_transport(ContextType::Rpc, Pat("first"))
                    .handler(Probe::<Self>::run),
            )
        }

        /// Connects two servers.
        fn configure(module: &mut ModuleBuilder) {
            module.connect(Fake::new("m1")).connect(Fake::new("m2"));
        }
    }

    /// Stops an application that serves, once `event` has been logged, and returns the log.
    async fn serve_until<M: Module>(app: crate::App<M, NoHttp>, event: &str) -> Vec<String> {
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        wait_for(event).await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        take_log()
    }

    /// CO-R1: a server connected by a module starts and stops with the application, with no call to
    /// `App::connect`, and sees the handlers like the others.
    #[tokio::test]
    async fn co_r1_a_module_connects_a_server() {
        let app = microservice::<Connecting>().await;
        let events = serve_until(app, "start m2").await;
        let expected = [
            "register m1 1",
            "register m2 1",
            "bootstrap",
            "start m1",
            "start m2",
        ];
        assert_eq!(events[..5], expected, "{events:?}");
        assert!(events.contains(&"stopped m1".to_owned()), "{events:?}");
        assert!(events.contains(&"stopped m2".to_owned()), "{events:?}");
        assert_eq!(events.last().map(String::as_str), Some("shutdown"));
    }

    /// CO-R1: the servers of modules come behind those of `App::connect`, which is called later in `main`.
    #[tokio::test]
    async fn co_r1_servers_of_modules_follow_those_of_the_application() {
        let mut app = microservice::<Connecting>().await;
        app.connect(Fake::new("a"));
        let events = serve_until(app, "start m2").await;
        let starts: Vec<_> = events
            .iter()
            .filter(|event| event.starts_with("start "))
            .collect();
        assert_eq!(starts, ["start a", "start m1", "start m2"]);
    }

    /// CO-R1: servers of several modules come in pre-order from the root, whatever the order in which the
    /// modules were created.
    #[tokio::test]
    async fn co_r1_modules_connect_in_pre_order() {
        let app = Factory::create_with_adapter::<tree::Root, _>(NoHttp)
            .await
            .unwrap();
        let events = serve_until(app, "start c").await;
        let starts: Vec<_> = events
            .iter()
            .filter(|event| event.starts_with("start "))
            .collect();
        assert_eq!(starts, ["start root", "start a", "start c", "start b"]);
    }

    /// CO-R2: a module that several modules import is configured once, so it connects its server once.
    #[tokio::test]
    async fn co_r2_a_shared_module_connects_once() {
        let app = Factory::create_with_adapter::<tree::Root, _>(NoHttp)
            .await
            .unwrap();
        let events = serve_until(app, "start c").await;
        let starts = events.iter().filter(|event| *event == "start c").count();
        assert_eq!(starts, 1, "{events:?}");
    }

    /// CO-R3: `serve_connected` does not warn that there is no server when a module has one.
    #[tokio::test]
    async fn co_r3_a_server_of_a_module_is_enough() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let app = microservice::<Connecting>().await;
        serve_until(app, "start m2").await;
        let warnings = captured
            .events()
            .into_iter()
            .filter(|(level, text)| *level == tracing::Level::WARN && text.contains("no server"))
            .count();
        assert_eq!(warnings, 0);
    }

    /// An application context serves nothing: the server of a module is not registered and not started.
    #[tokio::test]
    async fn an_application_context_ignores_servers_of_modules() {
        let mut context = Factory::create_application_context::<Probe<Connecting>>()
            .await
            .unwrap();
        context.close().await.unwrap();
        let events = take_log();
        assert_eq!(events, ["bootstrap", "shutdown"]);
    }

    /// A server of a module does not make an HTTP application serve differently: `init` registers it, the port
    /// opens after it starts.
    #[tokio::test]
    async fn a_hybrid_application_starts_the_server_of_a_module() {
        let app = Factory::create_with_adapter::<Probe<Connecting>, _>(TestHttp)
            .await
            .unwrap();
        let handle = app.shutdown_handle();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let serving = tokio::spawn(app.listen(listener));
        wait_for("start m2").await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        assert!(take_log().contains(&"stopped m1".to_owned()));
    }

    /// The application stays `Sync` although the servers inside it are only `Send`.
    #[test]
    fn the_application_is_sync() {
        /// Fails to compile unless `T` is `Sync`.
        fn is_sync<T: Sync>() {}
        is_sync::<crate::App<Probe<Connecting>, NoHttp>>();
        is_sync::<ModuleBuilder>();
    }

    /// Four modules: `Root` imports `A` and `B`, which both import `C`. Each connects a server of its own name.
    mod tree {
        use super::*;

        /// Defines a module that connects `Fake` named `$label` and imports `$imports`.
        macro_rules! node {
            ($name:ident, $label:literal, ($($import:ty),*)) => {
                /// A module of the tree.
                pub struct $name;

                impl Module for $name {
                    type Imports = ($(Arc<$import>,)*);

                    /// Creates the module.
                    async fn create(_imports: Self::Imports) -> Result<Self> {
                        Ok(Self)
                    }

                    /// Connects a server named after the module.
                    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                        module.connect(Fake::new($label));
                    }
                }
            };
        }

        node!(C, "c", ());
        node!(A, "a", (C));
        node!(B, "b", (C));
        node!(Root, "root", (A, B));
    }

    /// HY2-c: a server connected after `init` is dropped and never started.
    #[tokio::test]
    async fn hy2_c_connect_after_init_has_no_effect() {
        let mut app = microservice::<Levels>().await;
        app.init().await.unwrap();
        app.connect(Fake::new("late"));
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        wait_for("bootstrap").await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        let events = take_log();
        assert!(
            !events.iter().any(|event| event.contains("late")),
            "{events:?}"
        );
    }

    /// HY1 with HTTP: the connected servers start before the HTTP port is opened, and both stop on request.
    #[tokio::test]
    async fn hy1_hybrid_application_serves_both() {
        let mut app = Factory::create_with_adapter::<Probe<Levels>, _>(TestHttp)
            .await
            .unwrap();
        app.connect(Fake::new("a"));
        let handle = app.shutdown_handle();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let serving = tokio::spawn(app.listen(listener));
        wait_for("start a").await;
        handle.shutdown();
        serving.await.unwrap().unwrap();
        assert!(take_log().contains(&"stopped a".to_owned()));
    }

    /// HY1-b: when the HTTP port cannot be bound, the started servers stop and the hooks run once.
    #[tokio::test]
    async fn hy1_failed_bind_stops_connected_servers() {
        let mut app = Factory::create_with_adapter::<Probe<Levels>, _>(TestHttp)
            .await
            .unwrap();
        app.connect(Fake::new("a"));
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = taken.local_addr().unwrap();
        let error = app.listen(address).await.unwrap_err();
        assert!(
            matches!(&error, AppError::Listen { address: named, .. } if *named == address.to_string()),
            "{error}"
        );
        let events = take_log();
        assert!(
            events.ends_with(&["stopped a".to_owned(), "shutdown".to_owned()]),
            "{events:?}"
        );
    }

    /// MP8: HTTP application counts its handlers of other transports; the warning is only for them.
    #[tokio::test]
    async fn mp8_counts_handlers_without_a_server() {
        let mut app = Factory::create_with_adapter::<Probe<Levels>, _>(TestHttp)
            .await
            .unwrap();
        app.init().await.unwrap();
        assert_eq!(app.routes().unwrap().len(), 1);
        assert_eq!(count_transport_handlers(app.registry().modules), 3);
        let empty = Factory::create_with_adapter::<Probe<Mismatch<3>>, _>(TestHttp)
            .await
            .unwrap();
        assert_eq!(count_transport_handlers(empty.registry().modules), 0);
    }

    /// The server registered by a test that does not check handlers is left alone.
    #[tokio::test]
    async fn register_may_ignore_the_registry() {
        let mut app = microservice::<Levels>().await;
        let quiet = Fake {
            check: false,
            ..Fake::new("q")
        };
        app.connect(quiet);
        app.init().await.unwrap();
        assert_eq!(take_log(), ["bootstrap"]);
        app.close().await.unwrap();
    }

    /// `NoHttp` compiles no HTTP route.
    #[tokio::test]
    async fn no_http_compiles_no_route() {
        let mut app = microservice::<Levels>().await;
        app.init().await.unwrap();
        assert!(app.routes().unwrap().is_empty());
    }

    /// SM4-d (core part): `NoHttp` refuses `https` with the text of SM-R10, before it binds anything.
    #[tokio::test]
    async fn no_http_refuses_https() {
        let mut app = microservice::<Levels>().await;
        app.set_https_options(crate::HttpsOptions::from_pem("cert", "key"));
        app.connect(Fake::new("f"));
        take_log();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let error = app.listen(listener).await.unwrap_err();
        // Neither a hook nor the connected server ran: the settings were checked first.
        assert!(!take_log().iter().any(|event| event.contains("bootstrap")
            || event.contains("register")
            || event.contains("start")));
        assert!(matches!(error, AppError::Listen { .. }), "{error}");
        assert!(
            error
                .to_string()
                .ends_with("HTTPS needs the `tls` feature of pravel-platform-axum"),
            "{error}"
        );
    }
}

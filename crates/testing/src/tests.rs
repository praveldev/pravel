//! Tests of the testing module, the overrides, the requests and the in-memory microservice, with hand-written
//! modules (groups OV, OE, TM, RQ and IM of the design notes).

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::{cell::Cell, cell::RefCell, collections::HashMap, sync::Arc};

use pravel_common::{
    CanActivate, Exception, ExecutionContext, OnApplicationShutdown, OnModuleInit, Result,
    ShutdownSignal, StatusCode, Value,
};
use pravel_core::{
    AppError, Controller, ControllerBuilder, Factory, Injectable, Module, ModuleBuilder,
    ProviderCell, RequestProvider, RequestScoped, RequestScopedArg, RouteBuilder, body, header,
    query,
};
use serde_json::json;

use crate::{Test, request};

thread_local! {
    /// How many times the real `Database` was built in the current test. Each test runs on its own thread.
    static DATABASES: Cell<usize> = const { Cell::new(0) };
    /// How many times the real clock was built in the current test.
    static CLOCKS: Cell<usize> = const { Cell::new(0) };
    /// What happened in the current test.
    static LOG: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Appends an event to the log of the current test.
fn record(event: &'static str) {
    LOG.with_borrow_mut(|log| log.push(event));
}

/// Returns the events so far and clears the log.
fn take_log() -> Vec<&'static str> {
    LOG.take()
}

/// A provider that is private to `DbModule`.
struct Database {
    name: String,
}

impl Database {
    /// Opens the real database, which counts.
    fn open() -> Self {
        DATABASES.set(DATABASES.get() + 1);
        Self {
            name: "real".to_owned(),
        }
    }

    /// Builds a fake one.
    fn fake(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }
}

impl OnModuleInit for Database {
    /// Records that the hook ran.
    async fn on_module_init(&self) -> Result<()> {
        record("database init");
        Ok(())
    }
}

/// An interface.
trait Clock: Send + Sync {
    /// Returns a number that tells which clock this is.
    fn now(&self) -> u64;
}

/// The clock of production.
struct SystemClock;

impl Clock for SystemClock {
    /// Returns 1.
    fn now(&self) -> u64 {
        1
    }
}

/// A clock for tests.
struct FixedClock(u64);

impl Clock for FixedClock {
    /// Returns the fixed number.
    fn now(&self) -> u64 {
        self.0
    }
}

/// Imported by `AppModule`; exports nothing.
struct DbModule {
    database: Arc<Database>,
    clock: Arc<dyn Clock>,
}

impl Module for DbModule {
    type Imports = ();

    /// Creates the providers through cells, as an overridable hand-written module does.
    async fn create((): ()) -> Result<Self> {
        let database = ProviderCell::<Database>::new()
            .get_or_init(async { Ok(Arc::new(Database::open())) })
            .await?;
        let clock = ProviderCell::<dyn Clock>::new()
            .get_or_init(async {
                CLOCKS.set(CLOCKS.get() + 1);
                let clock: Arc<dyn Clock> = Arc::new(SystemClock);
                Ok(clock)
            })
            .await?;
        Ok(Self { database, clock })
    }

    /// Schedules the hooks of the database and of the module.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.on_module_init(&self.database);
        module.on_module_init(self);
    }
}

impl OnModuleInit for DbModule {
    /// Records that the hook ran.
    async fn on_module_init(&self) -> Result<()> {
        record("module init");
        Ok(())
    }
}

/// A guard that refuses every request.
struct Roles;

impl CanActivate for Roles {
    /// Refuses.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(false)
    }
}

/// A guard that lets every request in.
struct AllowAll;

impl CanActivate for AllowAll {
    /// Lets the request in.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        record("allow");
        Ok(true)
    }
}

/// The controller of `AppModule`.
struct Api {
    database: Arc<Database>,
    clock: Arc<dyn Clock>,
}

impl Controller for Api {
    type Injectables = ();

    /// Declares three routes.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("api")
            .route(
                RouteBuilder::get("who")
                    .params((query("q"), header("x-test")))
                    .use_guards(Roles)
                    .handler(Self::who),
            )
            .route(
                RouteBuilder::post("echo")
                    .params((body(),))
                    .handler(Self::echo),
            )
            .route(RouteBuilder::get("plain").handler(Self::plain))
    }
}

impl Api {
    /// Describes the providers and the request.
    async fn who(self: Arc<Self>, q: Value, x_test: Value) -> Result<Value> {
        Ok(json!({"db": self.database.name, "now": self.clock.now(), "q": q, "h": x_test}))
    }

    /// Returns the body.
    async fn echo(self: Arc<Self>, body: Value) -> Result<Value> {
        Ok(body)
    }

    /// Answers with a text.
    async fn plain(self: Arc<Self>) -> Result<String> {
        Ok("plain".to_owned())
    }
}

/// The root module: imports `DbModule` and owns the controller.
struct AppModule {
    api: Arc<Api>,
}

impl Module for AppModule {
    type Imports = (Arc<DbModule>,);

    /// Creates the controller from what the private fields of `DbModule` hold.
    async fn create((db,): (Arc<DbModule>,)) -> Result<Self> {
        let api = Api {
            database: db.database.clone(),
            clock: db.clock.clone(),
        };
        Ok(Self { api: Arc::new(api) })
    }

    /// Registers the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.api, ());
    }
}

/// OV1-a and OV2-a: a private provider two levels below the root is replaced, and its constructor never runs.
#[tokio::test]
async fn ov1_a_a_private_provider_is_replaced() {
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database::fake("fake")))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<Database>().unwrap().name, "fake");
    assert_eq!(module.get::<Api>().unwrap().database.name, "fake");
    assert_eq!(DATABASES.get(), 0);
}

/// OV1-c: the token `dyn Clock` is replaced, and the class behind it is not built.
#[tokio::test]
async fn ov1_c_a_dyn_token_is_replaced() {
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(FixedClock(7)))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<dyn Clock>().unwrap().now(), 7);
    assert_eq!(CLOCKS.get(), 0);
}

/// OV3-a: `use_factory` runs once for the module that declares the provider.
#[tokio::test]
async fn ov3_a_a_factory_runs_once() {
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<Database>()
        .use_factory(|| async { Ok(Arc::new(Database::fake("made"))) })
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<Database>().unwrap().name, "made");
}

/// OV3-b: a failing factory fails `compile` with the error and the name of the module.
#[tokio::test]
async fn ov3_b_a_failing_factory() {
    let result = Test::create_testing_module::<AppModule>()
        .override_provider::<Database>()
        .use_factory(|| async { Err(Exception::from(std::io::Error::other("no disk"))) })
        .compile()
        .await;
    match result {
        Err(AppError::Module { module, source, .. }) => {
            assert_eq!(module, "DbModule");
            assert_eq!(source.to_string(), "no disk");
        }
        other => panic!("{:?}", other.err()),
    }
}

/// OV5-a: a second override of one type replaces the first.
#[tokio::test]
async fn ov5_a_the_second_override_wins() {
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database::fake("first")))
        .override_provider::<Database>()
        .use_value(Arc::new(Database::fake("second")))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<Database>().unwrap().name, "second");
}

/// OV7-a and OV7-b: overrides that replaced nothing fail `compile`, and the error names exactly those.
#[tokio::test]
async fn ov7_a_unused_overrides_are_listed() {
    let result = Test::create_testing_module::<AppModule>()
        .override_provider::<SystemClock>()
        .use_value(Arc::new(SystemClock))
        .override_provider::<Database>()
        .use_value(Arc::new(Database::fake("used")))
        .override_guard::<AllowAll>()
        .use_value(AllowAll)
        .compile()
        .await;
    let text = result.unwrap_err().to_string();
    assert!(
        text.starts_with("these overrides replaced nothing: "),
        "{text}"
    );
    assert!(
        text.contains("`override_provider::<pravel_testing::tests::SystemClock>`"),
        "{text}"
    );
    assert!(
        text.contains("`override_guard::<pravel_testing::tests::AllowAll>`"),
        "{text}"
    );
    assert!(!text.contains("Database"), "{text}");
}

/// OV9-a: concurrent compilations each see their own overrides, also on several threads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ov9_a_compilations_do_not_see_each_other() {
    let tasks: Vec<_> = (0..20)
        .map(|number| {
            tokio::spawn(async move {
                let name = format!("db{number}");
                let module = Test::create_testing_module::<AppModule>()
                    .override_provider::<Database>()
                    .use_value(Arc::new(Database::fake(&name)))
                    .compile()
                    .await
                    .unwrap();
                tokio::task::yield_now().await;
                assert_eq!(module.get::<Database>().unwrap().name, name);
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap();
    }
}

/// OV9-b: the factory of the application, used after `compile`, builds the real provider.
#[tokio::test]
async fn ov9_b_the_real_provider_after_compile() {
    let _module = Test::create_testing_module::<AppModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database::fake("fake")))
        .compile()
        .await
        .unwrap();
    assert_eq!(DATABASES.get(), 0);
    let _context = Factory::create_application_context::<AppModule>()
        .await
        .unwrap();
    assert_eq!(DATABASES.get(), 1);
}

/// OE1-a: a guard of a route is replaced, and the request gets through.
#[tokio::test]
async fn oe1_a_a_route_guard_is_replaced() {
    let refused = {
        let mut app = Test::create_testing_module::<AppModule>()
            .compile()
            .await
            .unwrap()
            .create_application();
        app.init().await.unwrap();
        request(&app).get("/api/who").send().await.unwrap()
    };
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    take_log();
    let mut app = Test::create_testing_module::<AppModule>()
        .override_guard::<Roles>()
        .use_value(AllowAll)
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(FixedClock(7)))
        .compile()
        .await
        .unwrap()
        .create_application();
    app.init().await.unwrap();
    let response = request(&app)
        .get("/api/who?q=1")
        .header("x-test", "yes")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.json::<Value>().unwrap(),
        json!({"db": "real", "now": 7, "q": "1", "h": "yes"})
    );
    assert_eq!(take_log(), ["database init", "module init", "allow"]);
}

/// TM1-a: no hook runs before `init`; those of a replaced provider run on the replacement (OV8).
#[tokio::test]
async fn tm1_a_hooks_wait_for_init() {
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database::fake("fake")))
        .compile()
        .await
        .unwrap();
    assert!(take_log().is_empty());
    let mut app = module.create_application();
    assert!(take_log().is_empty());
    app.init().await.unwrap();
    assert_eq!(take_log(), ["database init", "module init"]);
}

/// TM2-a: `get` finds private providers, `dyn` tokens and controllers, and gives what the application uses.
#[tokio::test]
async fn tm2_a_get_finds_what_was_created() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let database = module.get::<Database>().unwrap();
    let api = module.get::<Api>().unwrap();
    assert!(Arc::ptr_eq(&database, &api.database));
    assert_eq!(module.get::<dyn Clock>().unwrap().now(), 1);
}

/// TM2-b: `get` of a type nobody created fails with advice.
#[tokio::test]
async fn tm2_b_get_of_an_unknown_type() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let text = module.get::<String>().unwrap_err().to_string();
    assert!(
        text.starts_with("no module created `alloc::string::String`"),
        "{text}"
    );
}

/// A provider that two modules create on their own.
#[derive(Debug)]
struct Counter;

/// Module number `N`, which has its own `Counter`.
struct Twin<const N: u8>(Arc<Counter>);

impl<const N: u8> Module for Twin<N> {
    type Imports = ();

    /// Creates the counter through a cell.
    async fn create((): ()) -> Result<Self> {
        let counter = ProviderCell::<Counter>::new()
            .get_or_init(async { Ok(Arc::new(Counter)) })
            .await?;
        Ok(Self(counter))
    }
}

/// Imports both twins.
struct Pair;

impl Module for Pair {
    type Imports = (Arc<Twin<1>>, Arc<Twin<2>>);

    /// Looks at both counters.
    async fn create((one, two): Self::Imports) -> Result<Self> {
        let _counters = (&one.0, &two.0);
        Ok(Self)
    }
}

/// TM2-b: two instances make `get` fail, one shared instance does not.
#[tokio::test]
async fn tm2_b_get_with_two_instances() {
    let module = Test::create_testing_module::<Pair>()
        .compile()
        .await
        .unwrap();
    let text = module.get::<Counter>().unwrap_err().to_string();
    assert!(text.contains("two modules have their own"), "{text}");
    let shared = Test::create_testing_module::<Pair>()
        .override_provider::<Counter>()
        .use_value(Arc::new(Counter))
        .compile()
        .await
        .unwrap();
    assert!(shared.get::<Counter>().is_ok());
    let each = Test::create_testing_module::<Pair>()
        .override_provider::<Counter>()
        .use_factory(|| async { Ok(Arc::new(Counter)) })
        .compile()
        .await
        .unwrap();
    assert!(
        each.get::<Counter>()
            .unwrap_err()
            .to_string()
            .contains("cannot choose")
    );
}

/// TM3-a: a failing hook fails `create_application_context`, after the shutdown hooks ran.
#[tokio::test]
async fn tm3_a_a_failing_hook_in_a_context() {
    /// Fails when it initializes, and records its shutdown.
    struct Fragile;

    impl Module for Fragile {
        type Imports = ();

        /// Creates the module.
        async fn create((): ()) -> Result<Self> {
            Ok(Self)
        }

        /// Schedules the hooks.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.on_module_init(self).on_application_shutdown(self);
        }
    }

    impl OnModuleInit for Fragile {
        /// Always fails.
        async fn on_module_init(&self) -> Result<()> {
            Err(Exception::from(std::io::Error::other("broken")))
        }
    }

    impl OnApplicationShutdown for Fragile {
        /// Records the shutdown.
        async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
            record("shutdown");
            Ok(())
        }
    }

    let module = Test::create_testing_module::<Fragile>()
        .compile()
        .await
        .unwrap();
    match module.create_application_context().await {
        Err(AppError::Hook { hook, .. }) => assert_eq!(hook, "on_module_init"),
        other => panic!("{:?}", other.err()),
    }
    assert_eq!(take_log(), ["shutdown"]);
}

/// Initializes the application of `AppModule`.
async fn started() -> pravel_core::App<AppModule, pravel_platform_axum::AxumAdapter> {
    let mut app = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap()
        .create_application();
    app.init().await.unwrap();
    app
}

/// RQ1-a: a JSON body, a method and a raw text come back as sent.
#[tokio::test]
async fn rq1_a_requests_are_received_as_sent() {
    let app = started().await;
    let agent = request(&app);
    let response = agent
        .post("/api/echo")
        .json(json!({"a": [1, 2]}))
        .send()
        .await
        .unwrap();
    assert!(response.status.is_success());
    assert_eq!(response.json::<Value>().unwrap(), json!({"a": [1, 2]}));
    let plain = agent.get("/api/plain").send().await.unwrap();
    assert_eq!(plain.status, StatusCode::OK);
    assert!(plain.text().contains("plain"));
    let raw = agent
        .post("/api/echo")
        .header("content-type", "application/json")
        .body("[true]")
        .send()
        .await
        .unwrap();
    assert_eq!(raw.json::<Value>().unwrap(), json!([true]));
}

/// RQ1-d: a content type set by the user wins, in both orders.
#[tokio::test]
async fn rq1_d_the_users_content_type_wins() {
    let app = started().await;
    let agent = request(&app);
    for first in [true, false] {
        let mut request = agent.post("/api/echo");
        if first {
            request = request.header("content-type", "application/json; charset=utf-8");
        }
        request = request.json(json!([1]));
        if !first {
            request = request.header("content-type", "application/json; charset=utf-8");
        }
        let response = request.send().await.unwrap();
        assert!(response.status.is_success());
        assert_eq!(response.json::<Value>().unwrap(), json!([1]));
    }
}

/// RQ1-b: an unknown path gets the 404 of the application.
#[tokio::test]
async fn rq1_b_an_unknown_path() {
    let app = started().await;
    let response = request(&app).delete("/missing").send().await.unwrap();
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(response.json::<Value>().unwrap()["statusCode"], json!(404));
}

/// RQ2-a: an agent made before `init`, a bad header and a body that does not serialize fail `send`.
#[tokio::test]
async fn rq2_a_mistakes_fail_send() {
    let mut app = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap()
        .create_application();
    let early = request(&app);
    app.init().await.unwrap();
    let error = early.get("/api/plain").send().await.unwrap_err();
    assert!(matches!(
        error.downcast_ref::<AppError>(),
        Some(AppError::NotInitialized)
    ));
    let agent = request(&app);
    assert!(
        agent
            .get("/api/plain")
            .header("bad name", "x")
            .send()
            .await
            .is_err()
    );
    assert!(
        agent
            .get("/api/plain")
            .header("x", "bad\nvalue")
            .send()
            .await
            .is_err()
    );
    assert!(agent.get("not a path").send().await.is_err());
    let keys: HashMap<(u8, u8), u8> = HashMap::from([((1, 2), 3)]);
    assert!(agent.post("/api/echo").json(keys).send().await.is_err());
    assert!(agent.get("/api/plain").send().await.is_ok());
}

#[cfg(feature = "microservices")]
mod in_memory {
    //! The in-memory microservice (group IM).

    use std::time::Duration;

    use pravel_common::ParseIntPipe;
    use pravel_common::{BeforeApplicationShutdown, ForbiddenException, RpcException};
    use pravel_core::{param, payload};
    use pravel_microservices::{
        ClientError, ClientProxy, TcpClient, TcpContext, event_pattern, message_pattern,
        rpc_context,
    };
    use tokio::sync::{Notify, Semaphore};

    use super::*;

    /// The name of the service that the clients call.
    enum Calc {}

    /// A module that is also its controller.
    struct CalcModule;

    impl Module for CalcModule {
        type Imports = ();

        /// Creates the module.
        async fn create((): ()) -> Result<Self> {
            Ok(Self)
        }

        /// Declares the controller and the hooks.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(self, ());
            module.on_application_shutdown(self);
            module.before_application_shutdown(self);
        }
    }

    impl BeforeApplicationShutdown for CalcModule {
        /// Records the phase.
        async fn before_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
            record("before shutdown");
            Ok(())
        }
    }

    impl OnApplicationShutdown for CalcModule {
        /// Records the phase.
        async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
            record("shutdown");
            Ok(())
        }
    }

    /// Lets the handler `slow` tell the test that it started.
    static STARTED: Notify = Notify::const_new();
    /// Holds the handler `slow` until the test releases it.
    static GATE: Semaphore = Semaphore::const_new(0);

    impl Controller for CalcModule {
        type Injectables = ();

        /// Declares the handlers.
        fn routes((): ()) -> ControllerBuilder<Self> {
            ControllerBuilder::new("")
                .route(
                    message_pattern("sum")
                        .params((payload().to::<Vec<i64>>(),))
                        .handler(Self::sum),
                )
                .route(
                    message_pattern("ctx")
                        .params((rpc_context::<TcpContext>(),))
                        .handler(Self::ctx),
                )
                .route(message_pattern("fail").handler(Self::fail))
                .route(message_pattern("slow").handler(Self::slow))
                .route(event_pattern("seen").handler(Self::seen))
                .route(event_pattern("seen").handler(Self::seen_and_fail))
        }
    }

    impl CalcModule {
        /// Adds numbers.
        async fn sum(self: Arc<Self>, numbers: Vec<i64>) -> Result<i64> {
            Ok(numbers.iter().sum())
        }

        /// Describes the context.
        async fn ctx(self: Arc<Self>, context: TcpContext) -> Result<String> {
            Ok(format!(
                "{}@{}",
                context.get_pattern(),
                context.peer_address()
            ))
        }

        /// Fails with a text.
        async fn fail(self: Arc<Self>) -> Result<()> {
            Err(RpcException::new("custom").into())
        }

        /// Waits until the test releases it.
        async fn slow(self: Arc<Self>) -> Result<i64> {
            STARTED.notify_one();
            if let Ok(permit) = GATE.acquire().await {
                permit.forget();
            }
            record("slow end");
            Ok(1)
        }

        /// Records the event.
        async fn seen(self: Arc<Self>) -> Result<()> {
            record("seen");
            Ok(())
        }

        /// Records the event, then fails.
        async fn seen_and_fail(self: Arc<Self>) -> Result<()> {
            record("seen and fail");
            Err(Exception::from(std::io::Error::other("handler failed")))
        }
    }

    /// The controller of a gateway, which asks the service for sums.
    struct Gateway {
        calc: Arc<ClientProxy<Calc>>,
    }

    impl Controller for Gateway {
        type Injectables = ();

        /// Declares `GET /sum/:a/:b`.
        fn routes((): ()) -> ControllerBuilder<Self> {
            ControllerBuilder::new("").route(
                RouteBuilder::get("sum/:a/:b")
                    .params((param("a").pipe(ParseIntPipe), param("b").pipe(ParseIntPipe)))
                    .handler(Self::sum),
            )
        }
    }

    impl Gateway {
        /// Asks the service for the sum.
        async fn sum(self: Arc<Self>, a: i64, b: i64) -> Result<i64> {
            Ok(self.calc.send::<i64>("sum", [a, b]).await?)
        }
    }

    /// The module of the gateway, whose client calls a port that nobody listens on until a test replaces it.
    struct GatewayModule {
        gateway: Arc<Gateway>,
    }

    impl Module for GatewayModule {
        type Imports = ();

        /// Creates the client through a cell, and the controller.
        async fn create((): ()) -> Result<Self> {
            let calc = ProviderCell::<ClientProxy<Calc>>::new()
                .get_or_init(async {
                    Ok(Arc::new(ClientProxy::new(TcpClient::new("127.0.0.1", 1))))
                })
                .await?;
            Ok(Self {
                gateway: Arc::new(Gateway { calc }),
            })
        }

        /// Registers the controller.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(&self.gateway, ());
        }
    }

    /// Section 1 of the design: the real gateway calls a service that runs in the same process, without a port.
    #[tokio::test]
    async fn s2_a_the_gateway_returns_the_sum() {
        let service = Test::create_testing_module::<CalcModule>()
            .compile()
            .await
            .unwrap()
            .start_microservice()
            .await
            .unwrap();
        let module = Test::create_testing_module::<GatewayModule>()
            .override_provider::<ClientProxy<Calc>>()
            .use_value(Arc::new(service.client()))
            .compile()
            .await
            .unwrap();
        let mut app = module.create_application();
        app.init().await.unwrap();
        let response = request(&app).get("/sum/2/4").send().await.unwrap();
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json::<Value>().unwrap(), json!(6));
        app.close().await.unwrap();
        service.close().await.unwrap();
    }

    /// IM2-a, IM3-a and IM4-a: requests and events work as over TCP, and `emit` waits for its handlers.
    #[tokio::test]
    async fn im_a_messages_and_events() {
        let service = Test::create_testing_module::<CalcModule>()
            .compile()
            .await
            .unwrap()
            .start_microservice()
            .await
            .unwrap();
        let client: ClientProxy<Calc> = service.client();
        assert_eq!(client.send::<i64>("sum", vec![1, 2, 3]).await.unwrap(), 6);
        assert_eq!(
            client.send::<String>("ctx", ()).await.unwrap(),
            "ctx@127.0.0.1:0"
        );
        match client.send::<()>("fail", ()).await {
            Err(ClientError::Remote(error)) => assert_eq!(error.to_string(), "custom"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            client.send::<()>("nothing", ()).await,
            Err(ClientError::Remote(_))
        ));
        take_log();
        client.emit("seen", ()).await.unwrap();
        let mut events = take_log();
        events.sort_unstable();
        assert_eq!(events, ["seen", "seen and fail"]);
        service.close().await.unwrap();
        assert_eq!(take_log(), ["before shutdown", "shutdown"]);
        assert!(matches!(
            client.send::<i64>("sum", vec![1]).await,
            Err(ClientError::Closed)
        ));
    }

    /// IM5-a: `close` waits for a running message whose caller gave up, then runs the shutdown hooks.
    #[tokio::test]
    async fn im5_a_close_waits_for_running_messages() {
        let service = Test::create_testing_module::<CalcModule>()
            .compile()
            .await
            .unwrap()
            .start_microservice()
            .await
            .unwrap();
        let client: ClientProxy<Calc> = service.client();
        let caller = tokio::spawn(async move { client.send::<i64>("slow", ()).await });
        STARTED.notified().await;
        caller.abort();
        let _ = caller.await;
        let closing = tokio::spawn(service.close());
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(!closing.is_finished());
        GATE.add_permits(1);
        tokio::time::timeout(Duration::from_secs(5), closing)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(take_log(), ["before shutdown", "slow end", "shutdown"]);
    }

    /// IM6-a: `start_microservice_with` adds a global guard that runs for messages.
    #[tokio::test]
    async fn im6_a_global_components() {
        /// Refuses every message.
        struct Deny;

        impl CanActivate for Deny {
            /// Refuses with a forbidden exception.
            async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
                Err(ForbiddenException::new("no").into())
            }
        }

        let service = Test::create_testing_module::<CalcModule>()
            .compile()
            .await
            .unwrap()
            .start_microservice_with(|service| {
                service.use_global_guards(Deny);
            })
            .await
            .unwrap();
        let client: ClientProxy<Calc> = service.client();
        assert!(matches!(
            client.send::<i64>("sum", vec![1]).await,
            Err(ClientError::Remote(_))
        ));
        service.close().await.unwrap();
    }

    /// IM1-b: a failing `init` is reported as the error of the application.
    #[tokio::test]
    async fn im1_b_a_failing_init() {
        /// Two handlers for one message pattern.
        struct Twice;

        impl Module for Twice {
            type Imports = ();

            /// Creates the module.
            async fn create((): ()) -> Result<Self> {
                Ok(Self)
            }

            /// Declares the controller.
            fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                module.controller(self, ());
            }
        }

        impl Controller for Twice {
            type Injectables = ();

            /// Declares the same pattern twice.
            fn routes((): ()) -> ControllerBuilder<Self> {
                ControllerBuilder::new("")
                    .route(message_pattern("a").handler(Self::first))
                    .route(message_pattern("a").handler(Self::second))
            }
        }

        impl Twice {
            /// Does nothing.
            async fn first(self: Arc<Self>) -> Result<()> {
                Ok(())
            }

            /// Does nothing.
            async fn second(self: Arc<Self>) -> Result<()> {
                Ok(())
            }
        }

        let module = Test::create_testing_module::<Twice>()
            .compile()
            .await
            .unwrap();
        assert!(matches!(
            module.start_microservice().await.err(),
            Some(AppError::InvalidHandler { .. })
        ));
    }
}

/// Marker of the first instance of `Instance`.
struct First;

/// Marker of the second instance of `Instance`.
struct Second;

/// A provider of a generic module: one type for each marker.
struct Item<O> {
    name: String,
    marker: std::marker::PhantomData<fn() -> O>,
}

/// A module generic over its marker, which creates its item through a cell, as an overridable module does.
struct Instance<O> {
    #[allow(dead_code)]
    item: Arc<Item<O>>,
}

impl<O: Send + Sync + 'static> Module for Instance<O> {
    type Imports = ();

    /// Creates the item with the name `real`.
    async fn create((): ()) -> Result<Self> {
        let item = ProviderCell::<Item<O>>::new()
            .get_or_init(async {
                Ok(Arc::new(Item {
                    name: "real".to_owned(),
                    marker: std::marker::PhantomData,
                }))
            })
            .await?;
        Ok(Self { item })
    }
}

/// Root with both instances.
struct Both(
    #[allow(dead_code)] Arc<Instance<First>>,
    #[allow(dead_code)] Arc<Instance<Second>>,
);

impl Module for Both {
    type Imports = (Arc<Instance<First>>, Arc<Instance<Second>>);

    /// Keeps both modules.
    async fn create((first, second): Self::Imports) -> Result<Self> {
        Ok(Self(first, second))
    }
}

/// DM4: overriding a provider of a generic module replaces it in the instance of that marker only.
#[tokio::test]
async fn dm4_an_override_replaces_one_instance_of_a_generic_module() {
    let module = Test::create_testing_module::<Both>()
        .override_provider::<Item<First>>()
        .use_value(Arc::new(Item {
            name: "fake".to_owned(),
            marker: std::marker::PhantomData,
        }))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<Item<First>>().unwrap().name, "fake");
    assert_eq!(module.get::<Item<Second>>().unwrap().name, "real");
}

/// Names the provider that made an instance, so that a test sees which one ran.
struct Label(&'static str);

/// A request-scoped class that only carries the label of its provider.
struct Tenant(&'static str);

impl RequestScoped for Tenant {
    type Dependencies = (Arc<Label>,);

    /// Takes the label of the provider.
    async fn create((label,): Self::Dependencies, _ctx: &ExecutionContext) -> Result<Self> {
        Ok(Self(label.0))
    }
}

/// The controller whose handler argument is a request-scoped class.
struct Scoped;

impl Controller for Scoped {
    type Injectables = (Arc<RequestScopedArg<Tenant>>,);

    /// One route that answers with the label of the instance of the request.
    fn routes((arg,): Self::Injectables) -> ControllerBuilder<Self> {
        let handler =
            |_: Arc<Self>, tenant: Arc<Tenant>| async move { Ok::<_, Exception>(tenant.0) };
        ControllerBuilder::new("scoped")
            .route(RouteBuilder::get("").params((arg,)).handler(handler))
    }
}

/// Declares `RequestProvider<Tenant>` through a cell, as an overridable module does, and builds the argument from it.
struct ScopedModule {
    controller: Arc<Scoped>,
    arg: Arc<RequestScopedArg<Tenant>>,
}

impl Module for ScopedModule {
    type Imports = ();

    /// Creates the provider, then the argument that depends on it, as the macro does.
    async fn create((): ()) -> Result<Self> {
        let provider = ProviderCell::<RequestProvider<Tenant>>::new()
            .get_or_init(async {
                let provider =
                    RequestProvider::<Tenant>::inject((Arc::new(Label("real")),)).await?;
                Ok(Arc::new(provider))
            })
            .await?;
        let arg = RequestScopedArg::<Tenant>::inject((provider,)).await?;
        Ok(Self {
            controller: Arc::new(Scoped),
            arg: Arc::new(arg),
        })
    }

    /// Registers the controller with its argument.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.controller, (self.arg.clone(),));
    }
}

/// RS-X6 (testing part): `override_provider::<RequestProvider<T>>` reaches the handler argument, and without it the
/// real provider serves it.
#[tokio::test]
async fn rs_override_provider_reaches_the_request_scoped_argument() {
    for (replacement, expected) in [(None, "real"), (Some("fake"), "fake")] {
        let mut builder = Test::create_testing_module::<ScopedModule>();
        if let Some(label) = replacement {
            let fake = RequestProvider::<Tenant>::inject((Arc::new(Label(label)),))
                .await
                .unwrap();
            builder = builder
                .override_provider::<RequestProvider<Tenant>>()
                .use_value(Arc::new(fake));
        }
        let mut app = builder.compile().await.unwrap().create_application();
        app.init().await.unwrap();
        let answer = request(&app).get("/scoped").send().await.unwrap();
        assert_eq!(answer.text(), expected);
    }
}

/// GL13 and GL14: a test replaces the provider of a global module, and `get` finds it without an export of the root.
#[tokio::test]
async fn gl14_an_override_replaces_a_global_provider() {
    /// The key of the module's exports.
    struct Key;
    /// A provider of a global module.
    struct Greeting(&'static str);
    /// The global module, which creates its provider through a cell, as generated code does.
    struct Greetings(Arc<Greeting>);
    /// A root that takes the greeting without importing its module.
    struct Root;

    impl Module for Greetings {
        type Imports = ();

        /// Creates the provider. Never fails.
        async fn create((): ()) -> Result<Self> {
            let cell = ProviderCell::new();
            let real = async { Ok(Arc::new(Greeting("real"))) };
            Ok(Self(cell.get_or_init(real).await?))
        }
    }

    impl pravel_core::Global<Key> for Greeting {
        type Module = Greetings;

        /// Returns the shared `Greeting`.
        fn export(module: &Greetings) -> Arc<Self> {
            module.0.clone()
        }
    }

    impl Module for Root {
        type Imports = ();

        /// Takes the greeting. Fails when it cannot be created.
        async fn create((): ()) -> Result<Self> {
            pravel_core::global::<Greeting, _>().await?;
            Ok(Self)
        }
    }

    let module = Test::create_testing_module::<Root>()
        .override_provider::<Greeting>()
        .use_value(Arc::new(Greeting("fake")))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<Greeting>().unwrap().0, "fake");
}

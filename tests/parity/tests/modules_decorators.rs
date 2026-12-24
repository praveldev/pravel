//! Configurable modules (DM), custom decorators (CD) and parameters without an attribute (PI) of pravel 0.6, with
//! macros, and the macro-free twin of the scenarios that the spec asks for in both forms.
//!
//! NestJS 12.7.4 is the reference for the decorators (`applyDecorators` and `SetMetadata`, probe `dec` of the 0.6
//! parity round, which applies decorators bottom-up as TypeScript does) and for dynamic modules (`forRoot` and
//! `forRootAsync` import their own `imports` once, `configurable-module.builder.js`). Parameters without an
//! attribute (PI) have no NestJS counterpart; their tests compare the inferred form with the explicit form.
//!
//! Every test creates its own application and runs on its own thread, so the journal of `record` is its own.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{marker::PhantomData, sync::Mutex};

use axum::Router;
use pravel::{
    BoxFuture, ConnectedServer, Decorators, Export, GlobalEnhancers, HandlerRegistry,
    ModuleOptions, OptionsModule, RunningServer, prelude::*,
};
use pravel_parity::*;
use pravel_testing::{Test, request};
use serde::{Deserialize, Serialize};
use serde_json::json;

// ---------------------------------------------------------------------------------------------------------------
// DM: configurable modules
// ---------------------------------------------------------------------------------------------------------------

/// Settings of the database connection.
pub struct DbConfig {
    url: String,
}

/// The database configured by `O`, with the hooks that record which instance they belong to.
pub struct Database<O> {
    url: String,
    marker: PhantomData<fn() -> O>,
}

#[injectable]
impl<O: ModuleOptions<Options = DbConfig>> Database<O> {
    /// Records the creation. Fails when the URL is `fail`.
    fn new(config: Arc<DbConfig>) -> Result<Self> {
        record(format!("Database created {}", config.url));
        if config.url == "fail" {
            return Err(BadRequestException::new("cannot connect").into());
        }
        Ok(Self {
            url: config.url.clone(),
            marker: PhantomData,
        })
    }
}

impl<O: ModuleOptions<Options = DbConfig>> OnModuleInit for Database<O> {
    /// Records the hook with the URL.
    async fn on_module_init(&self) -> Result<()> {
        let _ = self.marker;
        record(format!("{} on_module_init", self.url));
        Ok(())
    }
}

impl<O: ModuleOptions<Options = DbConfig>> OnApplicationShutdown for Database<O> {
    /// Records the hook with the URL.
    async fn on_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
        record(format!("{} on_application_shutdown", self.url));
        Ok(())
    }
}

/// Owns the connection pool, configured by the application through `O`.
#[module(imports = [OptionsModule<O>], providers = [Database<O>], exports = [Database<O>])]
pub struct DbModule<O: ModuleOptions<Options = DbConfig>>;

/// Settings of the application, read by modules whose options are computed.
pub struct Config {
    reporting_url: String,
    archive_url: String,
}

/// Provides [`Config`] and records that it did.
#[module(
    providers = [{
        provide: Config,
        use_factory: || async {
            record("Config created");
            Ok(Config { reporting_url: "reporting".into(), archive_url: "archive".into() })
        },
    }],
    exports = [Config],
)]
pub struct ConfigModule;

/// Fixed options (`forRoot`).
pub struct MainDb;

impl ModuleOptions for MainDb {
    type Options = DbConfig;
    type Imports = ();

    /// Records the call and returns a fixed URL.
    async fn create((): ()) -> Result<DbConfig> {
        record("options MainDb");
        Ok(DbConfig { url: "main".into() })
    }
}

/// Options that come from the configuration (`forRootAsync` with `inject`).
pub struct ReportingDb;

impl ModuleOptions for ReportingDb {
    type Options = DbConfig;
    type Imports = (Arc<ConfigModule>,);

    /// Records the call and reads the URL from [`Config`].
    async fn create((config,): Self::Imports) -> Result<DbConfig> {
        record("options ReportingDb");
        Ok(DbConfig {
            url: config.get::<Config>().reporting_url.clone(),
        })
    }
}

/// A second set of options that come from the same configuration.
pub struct ArchiveDb;

impl ModuleOptions for ArchiveDb {
    type Options = DbConfig;
    type Imports = (Arc<ConfigModule>,);

    /// Records the call and reads the URL from [`Config`].
    async fn create((config,): Self::Imports) -> Result<DbConfig> {
        record("options ArchiveDb");
        Ok(DbConfig {
            url: config.get::<Config>().archive_url.clone(),
        })
    }
}

/// Options that cannot be created.
pub struct BrokenDb;

impl ModuleOptions for BrokenDb {
    type Options = DbConfig;
    type Imports = ();

    /// Always fails.
    async fn create((): ()) -> Result<DbConfig> {
        Err(BadRequestException::new("no url").into())
    }
}

/// Options whose connection fails.
pub struct Primary;

impl ModuleOptions for Primary {
    type Options = DbConfig;
    type Imports = ();

    /// Returns the URL that `Database::new` refuses.
    async fn create((): ()) -> Result<DbConfig> {
        Ok(DbConfig { url: "fail".into() })
    }
}

/// Reads every database.
#[injectable]
pub struct Reports {
    main: Arc<Database<MainDb>>,
    reporting: Arc<Database<ReportingDb>>,
    archive: Arc<Database<ArchiveDb>>,
}

/// Imports the configuration itself and three instances of the configurable module, two of which need it.
#[module(
    imports = [ConfigModule, DbModule<MainDb>, DbModule<ReportingDb>, DbModule<ArchiveDb>],
    providers = [Reports],
    exports = [Reports],
)]
pub struct AppModule;

/// DM1-a, DM1-b, DM2-a and the seam of two instances that need the same configuration: each instance has its own
/// database with its own URL; the options of each were created once; and `ConfigModule`, which the root and both
/// computed instances import, was created once.
#[tokio::test]
async fn dm1_dm2_instances_and_a_shared_configuration() {
    start_journal();
    let app = Factory::create_application_context::<AppModule>()
        .await
        .unwrap();
    let reports = app.get::<Reports>();
    let urls = [
        &reports.main.url,
        &reports.reporting.url,
        &reports.archive.url,
    ];
    assert_eq!(urls, ["main", "reporting", "archive"]);
    let events = take_journal();
    let count = |text: &str| events.iter().filter(|event| event.as_str() == text).count();
    assert_eq!(count("Config created"), 1, "{events:?}");
    for options in ["options MainDb", "options ReportingDb", "options ArchiveDb"] {
        assert_eq!(count(options), 1, "{events:?}");
    }
    // Options come before the providers that read them.
    let position = |text: &str| events.iter().position(|event| event == text).unwrap();
    assert!(position("options MainDb") < position("Database created main"));
    assert!(position("Config created") < position("options ReportingDb"));
    assert!(position("options ReportingDb") < position("Database created reporting"));
}

/// A feature module that reads the main database.
#[injectable]
pub struct Users {
    main: Arc<Database<MainDb>>,
}

/// Imports the main database.
#[module(imports = [DbModule<MainDb>], providers = [Users], exports = [Users])]
pub struct UsersModule;

/// A second feature module that reads the main database.
#[injectable]
pub struct Orders {
    main: Arc<Database<MainDb>>,
}

/// Imports the main database too.
#[module(imports = [DbModule<MainDb>], providers = [Orders], exports = [Orders])]
pub struct OrdersModule;

/// Imports both feature modules.
#[module(imports = [UsersModule, OrdersModule], exports = [Users, Orders])]
pub struct FeaturesModule;

/// DM2-b: two modules import the same instance and share it; its options were created once.
#[tokio::test]
async fn dm2_b_one_instance_for_two_importers() {
    start_journal();
    let app = Factory::create_application_context::<FeaturesModule>()
        .await
        .unwrap();
    assert!(Arc::ptr_eq(
        &app.get::<Users>().main,
        &app.get::<Orders>().main
    ));
    let events = take_journal();
    let count = |text: &str| events.iter().filter(|event| *event == text).count();
    assert_eq!(count("options MainDb"), 1);
    assert_eq!(count("Database created main"), 1);
}

/// Imports the module with broken options.
#[module(imports = [DbModule<BrokenDb>])]
pub struct BrokenRoot;

/// DM1-d: when the options fail, the error names the module that holds them, with its marker and the error, and no
/// provider of the database module was created.
#[tokio::test]
async fn dm1_d_failing_options() {
    let (module, text) = launch_error::<BrokenRoot>().await;
    assert_eq!(module, "OptionsModule<BrokenDb>");
    assert!(text.contains("no url"), "{text}");
    assert!(
        !take_journal()
            .iter()
            .any(|event| event.starts_with("Database created"))
    );
}

/// Imports the module whose database refuses to connect.
#[module(imports = [DbModule<Primary>])]
pub struct PrimaryRoot;

/// DM3-b: the error of a provider names the instance of the module, with its marker.
#[tokio::test]
async fn dm3_b_the_instance_is_named() {
    let (module, text) = launch_error::<PrimaryRoot>().await;
    assert_eq!(module, "DbModule<Primary>");
    assert!(text.contains("cannot connect"), "{text}");
}

/// Imports two instances, with hooks on their databases.
#[module(imports = [DbModule<MainDb>, DbModule<ReportingDb>, ConfigModule])]
pub struct HooksRoot;

/// DM3-a (L1 and L2 for each instance as a module of its own): each hook runs once per instance, the instances in
/// the order they are imported on the way up and in the reverse order on shutdown.
#[tokio::test]
async fn dm3_a_hooks_per_instance() {
    start_journal();
    let mut app = Factory::create_application_context::<HooksRoot>()
        .await
        .unwrap();
    let init: Vec<_> = take_journal()
        .into_iter()
        .filter(|event| event.ends_with("on_module_init"))
        .collect();
    assert_eq!(init, ["main on_module_init", "reporting on_module_init"]);
    app.close().await.unwrap();
    assert_eq!(
        take_journal(),
        [
            "reporting on_application_shutdown",
            "main on_application_shutdown"
        ]
    );
}

/// DM4: an override replaces the provider of one instance only.
#[tokio::test]
async fn dm4_override_one_instance() {
    let fake = Arc::new(Database::<MainDb> {
        url: "fake".into(),
        marker: PhantomData,
    });
    let app = Test::create_testing_module::<AppModule>()
        .override_provider::<Database<MainDb>>()
        .use_value(fake)
        .compile()
        .await
        .unwrap();
    let reports = app.get::<Reports>().unwrap();
    assert_eq!(reports.main.url, "fake");
    assert_eq!(reports.reporting.url, "reporting");
}

/// A controller of a configurable module, which reads its database.
#[injectable]
pub struct DbController<O: ModuleOptions<Options = DbConfig>> {
    database: Arc<Database<O>>,
}

#[controller("db")]
impl<O: ModuleOptions<Options = DbConfig>> DbController<O> {
    /// Answers with the URL.
    #[get]
    fn url(&self) -> String {
        self.database.url.clone()
    }
}

/// A configurable module with a controller.
#[module(
    imports = [OptionsModule<O>],
    providers = [Database<O>],
    controllers = [DbController<O>],
)]
pub struct ServedDbModule<O: ModuleOptions<Options = DbConfig>>;

/// Imports one instance of the module with a controller.
#[module(imports = [ServedDbModule<MainDb>])]
pub struct ServedRoot;

/// DM5-a: the routes of a controller in a configurable module are registered once, and answer.
#[tokio::test]
async fn dm5_a_a_controller_in_a_configurable_module() {
    let router = serve::<ServedRoot>().await;
    let answer = call("GET", "/db").send(&router).await;
    assert_eq!(answer.plain(), (200, "main"));
}

/// The module of the spec, written by hand (1.4): no macro.
pub struct HandDbModule<O: ModuleOptions<Options = DbConfig>> {
    database: Arc<Database<O>>,
}

impl<O: ModuleOptions<Options = DbConfig>> Module for HandDbModule<O> {
    type Imports = (Arc<OptionsModule<O>>,);

    /// Connects with the options of `O`. Fails when connecting fails.
    async fn create((options,): Self::Imports) -> Result<Self> {
        let config = options.get::<DbConfig>();
        let database = Database::<O> {
            url: config.url.clone(),
            marker: PhantomData,
        };
        Ok(Self {
            database: Arc::new(database),
        })
    }
}

impl<O: ModuleOptions<Options = DbConfig>> Export<Database<O>> for HandDbModule<O> {
    /// Returns the pool.
    fn export(&self) -> Arc<Database<O>> {
        self.database.clone()
    }
}

/// A root written by hand that imports two instances of the hand-written module and the configuration.
pub struct HandRoot {
    main: Arc<Database<MainDb>>,
    reporting: Arc<Database<ReportingDb>>,
}

impl Module for HandRoot {
    type Imports = (
        Arc<ConfigModule>,
        Arc<HandDbModule<MainDb>>,
        Arc<HandDbModule<ReportingDb>>,
    );

    /// Takes the database of each instance.
    async fn create((_, main, reporting): Self::Imports) -> Result<Self> {
        Ok(Self {
            main: main.get(),
            reporting: reporting.get(),
        })
    }
}

impl Export<Database<MainDb>> for HandRoot {
    /// Returns the main database.
    fn export(&self) -> Arc<Database<MainDb>> {
        self.main.clone()
    }
}

impl Export<Database<ReportingDb>> for HandRoot {
    /// Returns the reporting database.
    fn export(&self) -> Arc<Database<ReportingDb>> {
        self.reporting.clone()
    }
}

/// DM6-a: the hand-written generic module gives the results of DM1-a, DM1-b and DM2-a.
#[tokio::test]
async fn dm6_a_the_hand_written_module() {
    start_journal();
    let app = Factory::create_application_context::<HandRoot>()
        .await
        .unwrap();
    assert_eq!(app.get::<Database<MainDb>>().url, "main");
    assert_eq!(app.get::<Database<ReportingDb>>().url, "reporting");
    let events = take_journal();
    let count = |text: &str| events.iter().filter(|event| *event == text).count();
    assert_eq!(count("Config created"), 1);
    assert_eq!(count("options MainDb"), 1);
}

/// A class that has a hook for one marker only.
pub struct Narrow<T>(PhantomData<fn() -> T>);

#[injectable]
impl<T: Send + Sync + 'static> Narrow<T> {
    /// Creates the class.
    fn new() -> Self {
        Self(PhantomData)
    }
}

impl OnModuleInit for Narrow<u8> {
    /// Records the call, which never comes through a generic module.
    async fn on_module_init(&self) -> Result<()> {
        record("narrow on_module_init");
        Ok(())
    }
}

/// A generic module that provides the class above.
#[module(providers = [Narrow<T>])]
pub struct NarrowModule<T: Send + Sync + 'static>;

/// Imports the module with `u8`, the one type that the hook is written for.
#[module(imports = [NarrowModule<u8>])]
pub struct NarrowRoot;

/// DM6-b (the rule of spec 1.3 (5), P-7): a hook with a bound narrower than the module's is skipped without a word.
/// The test shows it so that nobody relies on it.
#[tokio::test]
async fn dm6_b_a_narrow_hook_does_not_run() {
    start_journal();
    Factory::create_application_context::<NarrowRoot>()
        .await
        .unwrap();
    assert!(take_journal().is_empty());
}

/// A class with a marker field.
#[injectable]
pub struct Cache<O: Send + Sync + 'static> {
    #[allow(dead_code)]
    config: Arc<DbConfig>,
    marker: PhantomData<fn() -> O>,
}

/// A module that provides the url and the cache.
#[module(
    providers = [{ provide: DbConfig, use_value: DbConfig { url: "cached".into() } }, Cache<O>],
    exports = [Cache<O>],
)]
pub struct CacheModule<O: Send + Sync + 'static>;

/// Imports one instance of the module above.
#[module(imports = [CacheModule<u8>], exports = [])]
pub struct CacheRoot;

/// DM6-c: `#[injectable]` on a struct with a `PhantomData` field compiles, and the marker is not a dependency
/// (the module provides `DbConfig` only).
#[tokio::test]
async fn dm6_c_a_marker_field_is_not_a_dependency() {
    Factory::create_application_context::<CacheRoot>()
        .await
        .unwrap();
}

// ---------------------------------------------------------------------------------------------------------------
// CD: custom decorators
// ---------------------------------------------------------------------------------------------------------------

/// Metadata of the decorators.
static K: MetadataKey<u8> = MetadataKey::new("k");

/// Marks a route as public (`@Public()`).
static IS_PUBLIC: MetadataKey<bool> = MetadataKey::new("is_public");

/// The decorator of the NestJS docs: `SetMetadata('isPublic', true)`.
fn public() -> Decorators {
    Decorators::new().set_metadata(&IS_PUBLIC, true)
}

/// Guard that records `<name>` and allows the request.
struct Named(&'static str);

impl CanActivate for Named {
    /// Records the call.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("guard {}", self.0));
        Ok(true)
    }
}

/// Creates a handler that records its name and answers it.
fn handler(
    name: &'static str,
) -> impl Fn(Arc<TestController>) -> BoxFuture<'static, Result<&'static str>> + Send + Sync {
    move |_| {
        record(format!("handler {name}"));
        Box::pin(async move { Ok(name) })
    }
}

/// CD1-a (builder, `applyDecorators(UseGuards(A), SetMetadata(K, 1))`): the guard runs, and the handler sees the
/// metadata.
#[tokio::test]
async fn cd1_a_route_apply() {
    let decorators = Decorators::new().use_guards(Named("A")).set_metadata(&K, 1);
    let route = RouteBuilder::get("x")
        .apply(decorators)
        .params((context(),))
        .handler(|_: Arc<TestController>, ctx: ExecutionContext| {
            record(format!("K={:?}", ctx.get_handler().metadata().get(&K)));
            async { Ok::<_, Exception>("ok") }
        });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let answer = call("GET", "/x").send(&router).await;
    assert_eq!(answer.plain(), (200, "ok"));
    assert_eq!(take_journal(), ["guard A", "K=Some(1)"]);
}

/// CD1-b: the guards of a controller's decorators come before the guards of the method.
#[tokio::test]
async fn cd1_b_controller_apply() {
    let route = RouteBuilder::get("x")
        .use_guards(Named("method"))
        .handler(handler("x"));
    let controller = ControllerBuilder::new("")
        .apply(Decorators::new().use_guards(Named("controller")))
        .route(route);
    let router = router(controller).await;
    call("GET", "/x").send(&router).await;
    assert_eq!(
        take_journal(),
        ["guard controller", "guard method", "handler x"]
    );
}

/// CD1-c: a nested set keeps the order of its own entries, after the ones added before it.
#[tokio::test]
async fn cd1_c_nested_sets() {
    let inner = Decorators::new()
        .use_guards(Named("inner 1"))
        .use_guards(Named("inner 2"));
    let outer = Decorators::new()
        .use_guards(Named("outer 1"))
        .apply(inner)
        .use_guards(Named("outer 2"));
    let route = RouteBuilder::get("x").apply(outer).handler(handler("x"));
    let router = router(ControllerBuilder::new("").route(route)).await;
    call("GET", "/x").send(&router).await;
    assert_eq!(
        take_journal(),
        [
            "guard outer 1",
            "guard inner 1",
            "guard inner 2",
            "guard outer 2",
            "handler x"
        ]
    );
}

/// Guard that lets in only routes marked public, as the `@Public()` pattern of the NestJS docs does.
#[injectable]
struct PublicGuard {
    reflector: Reflector,
}

impl CanActivate for PublicGuard {
    /// Allows a route with `IS_PUBLIC` set to true.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let public = self.reflector.get(&IS_PUBLIC, ctx.get_handler());
        Ok(public == Some(&true))
    }
}

/// Controller with one public route.
#[injectable]
struct DoorsController;

#[controller("doors")]
impl DoorsController {
    /// Is public.
    #[get("open")]
    #[apply(public())]
    fn open(&self) {}

    /// Is not.
    #[get("closed")]
    fn closed(&self) {}
}

/// Protects all routes with a global guard.
#[module(controllers = [DoorsController], providers = [{ provide: APP_GUARD, use_class: PublicGuard }])]
struct DoorsModule;

/// CD2-d (NestJS docs, `@Public()` with a global `AuthGuard` and `Reflector`): the route with the decorator passes
/// without a token and the others are refused with 403.
#[tokio::test]
async fn cd2_d_a_global_guard_reads_the_decorator() {
    let router = serve::<DoorsModule>().await;
    assert_eq!(call("GET", "/doors/open").send(&router).await.status, 200);
    assert_eq!(call("GET", "/doors/closed").send(&router).await.status, 403);
}

/// A route that starts with an expression.
#[injectable]
struct BuiltController;

#[controller("built")]
impl BuiltController {
    /// Is a GET route with a parameter and a status.
    #[route(RouteBuilder::get("x/:id"))]
    #[http_code(StatusCode::ACCEPTED)]
    fn http(&self, #[param("id")] id: u8) -> u8 {
        id
    }

    /// The same route written with `#[get]`.
    #[get("y/:id")]
    #[http_code(StatusCode::ACCEPTED)]
    fn plain(&self, #[param("id")] id: u8) -> u8 {
        id
    }
}

/// The controller above.
#[module(controllers = [BuiltController])]
struct BuiltModule;

/// CD4-a: `#[route(RouteBuilder::get("x"))]` is the same as `#[get("x")]`: same answer, same status, same 400.
#[tokio::test]
async fn cd4_a_route_is_get() {
    let router = serve::<BuiltModule>().await;
    for (route, plain) in [
        ("/built/x/7", "/built/y/7"),
        ("/built/x/seven", "/built/y/seven"),
    ] {
        let via_route = call("GET", route).send(&router).await;
        let via_get = call("GET", plain).send(&router).await;
        assert_eq!(via_route.plain(), via_get.plain(), "{route}");
    }
    let found = call("GET", "/built/x/7").send(&router).await;
    assert_eq!(found.plain(), (202, "7"));
    assert_eq!(
        call("GET", "/built/x/seven").send(&router).await.status,
        400
    );
}

/// What the handlers of the test transport listen to.
struct Topic(&'static str);

/// The kind of context of the test transport.
const KIND: ContextType = ContextType::Custom("topic");

/// A handler of another transport.
#[injectable]
struct TopicController;

#[controller]
impl TopicController {
    /// Handles a topic.
    #[route(RouteBuilder::for_transport(KIND, Topic("news")))]
    fn topic(&self, #[custom(custom_typed(|_| Ok(1_u8)))] _one: u8) {}
}

/// The controller above.
#[module(controllers = [TopicController])]
struct TopicModule;

/// Controller whose transport handler reads a body.
#[injectable]
struct WrongController;

#[controller]
impl WrongController {
    /// Reads an HTTP body that a topic does not have.
    #[route(RouteBuilder::for_transport(KIND, Topic("wrong")))]
    fn wrong(&self, #[body] _body: Value) {}
}

/// The controller above.
#[module(controllers = [WrongController])]
struct WrongModule;

/// Server that writes down the handlers it finds.
struct TopicServer(Arc<Mutex<Vec<String>>>);

impl ConnectedServer for TopicServer {
    /// Records binding and name of every handler. Fails when one is invalid.
    fn register(&mut self, handlers: &HandlerRegistry<'_>) -> Result<(), AppError> {
        for handler in handlers.compile::<Topic>(&GlobalEnhancers::default(), false)? {
            let found = format!("{} {}", handler.binding().0, handler.name());
            self.0.lock().unwrap().push(found);
        }
        Ok(())
    }

    /// Serves nothing until the shutdown. Never fails.
    fn start(
        self: Box<Self>,
        shutdown: BoxFuture<'static, ()>,
    ) -> BoxFuture<'static, Result<RunningServer, AppError>> {
        let running: RunningServer = Box::pin(async {
            shutdown.await;
            Ok(())
        });
        Box::pin(std::future::ready(Ok(running)))
    }
}

/// Initializes `M` with a [`TopicServer`]. Returns what the server found, or the error.
async fn with_topics<M: Module>() -> Result<Vec<String>, AppError> {
    let found = Arc::new(Mutex::new(Vec::new()));
    let mut app = Factory::create::<M>().await?;
    app.connect(TopicServer(found.clone()));
    app.init().await?;
    let found = found.lock().unwrap().clone();
    Ok(found)
}

/// CD4-b: a route that starts from `for_transport` is compiled by the transport that asks for it, and an argument
/// that its context does not have fails `init` with the context error.
#[tokio::test]
async fn cd4_b_a_route_of_another_transport() {
    let found = with_topics::<TopicModule>().await.unwrap();
    assert_eq!(found, ["news TopicController::topic"]);
    let error = with_topics::<WrongModule>().await.unwrap_err();
    assert!(matches!(error, AppError::InvalidHandler { .. }), "{error}");
}

// ---------------------------------------------------------------------------------------------------------------
// PI: parameters without an attribute
// ---------------------------------------------------------------------------------------------------------------

/// The query of the list route.
#[derive(Deserialize)]
struct Filter {
    page: u8,
}

/// The body of the create and update routes.
#[derive(Deserialize, Serialize)]
struct CatDto {
    name: String,
    age: u8,
}

/// The five usual routes, without an attribute on a parameter.
#[injectable]
struct InferredController;

#[controller("inferred")]
impl InferredController {
    /// Lists the page that the query asks for.
    #[get]
    fn find_all(&self, filter: Filter) -> String {
        format!("page {}", filter.page)
    }

    /// Finds one by id.
    #[get(":id")]
    fn find_one(&self, id: i64) -> String {
        format!("cat {id}")
    }

    /// Creates from the body.
    #[post]
    fn create(&self, dto: CatDto) -> CatDto {
        dto
    }

    /// Updates by id from the body.
    #[put(":id")]
    fn update(&self, id: i64, dto: CatDto) -> String {
        format!("update {id} {}", dto.name)
    }

    /// Removes by id.
    #[delete(":id")]
    fn remove(&self, id: i64) -> String {
        format!("remove {id}")
    }
}

/// The same five routes, with an attribute on every parameter.
#[injectable]
struct ExplicitController;

#[controller("explicit")]
impl ExplicitController {
    /// Lists the page that the query asks for.
    #[get]
    fn find_all(&self, #[query] filter: Filter) -> String {
        format!("page {}", filter.page)
    }

    /// Finds one by id.
    #[get(":id")]
    fn find_one(&self, #[param("id")] id: i64) -> String {
        format!("cat {id}")
    }

    /// Creates from the body.
    #[post]
    fn create(&self, #[body] dto: CatDto) -> CatDto {
        dto
    }

    /// Updates by id from the body.
    #[put(":id")]
    fn update(&self, #[param("id")] id: i64, #[body] dto: CatDto) -> String {
        format!("update {id} {}", dto.name)
    }

    /// Removes by id.
    #[delete(":id")]
    fn remove(&self, #[param("id")] id: i64) -> String {
        format!("remove {id}")
    }
}

/// Serves both forms.
#[module(controllers = [InferredController, ExplicitController])]
struct BothFormsModule;

/// One request to both controllers: the method, the path below the controller, the content type and the body.
type Case = (&'static str, &'static str, &'static str, &'static str);

/// Sends `case` to the controller at `base` and returns what came back.
async fn ask(router: &Router, base: &str, case: Case) -> (u16, Option<String>, String) {
    let (method, path, content_type, body) = case;
    let request = call(method, format!("/{base}{path}"));
    let request = if body.is_empty() && content_type.is_empty() {
        request
    } else {
        request.body(content_type, body)
    };
    let answer = request.send(router).await;
    (
        answer.status.as_u16(),
        answer.content_type.clone(),
        answer.text().to_owned(),
    )
}

/// PI1: the five usual routes answer the same with and without attributes, for good requests and for bad ones: a
/// wrong type in the path, in the query, a missing query, a malformed body, a body with a field of the wrong type
/// or a missing field, an empty body, a body of another content type, and a body of the wrong shape.
#[tokio::test]
async fn pi1_inferred_equals_explicit() {
    let router = serve::<BothFormsModule>().await;
    let json = "application/json";
    let cases: [Case; 20] = [
        ("GET", "?page=2", "", ""),
        ("GET", "/7", "", ""),
        ("POST", "", json, r#"{"name":"tom","age":3}"#),
        ("PUT", "/7", json, r#"{"name":"tom","age":3}"#),
        ("DELETE", "/7", "", ""),
        ("GET", "/seven", "", ""),
        ("GET", "?page=abc", "", ""),
        ("GET", "?page=", "", ""),
        ("GET", "", "", ""),
        ("GET", "?page=300", "", ""),
        ("POST", "", json, r#"{"name":"tom""#),
        ("POST", "", json, r#"{"name":"tom"}"#),
        ("POST", "", json, r#"{"name":"tom","age":"three"}"#),
        ("POST", "", json, ""),
        ("POST", "", "text/plain", r#"{"name":"tom","age":3}"#),
        ("POST", "", json, r"[1,2]"),
        ("POST", "", json, "null"),
        ("PUT", "/seven", json, r#"{"name":"tom","age":3}"#),
        ("PUT", "/7", json, r#"{"name":"tom"}"#),
        ("DELETE", "/seven", "", ""),
    ];
    let mut statuses = Vec::new();
    for case in cases {
        let inferred = ask(&router, "inferred", case).await;
        let explicit = ask(&router, "explicit", case).await;
        assert_eq!(inferred, explicit, "{} {}{}", case.0, case.1, case.3);
        statuses.push(inferred.0);
    }
    let expected = [
        200, 200, 201, 200, 200, 400, 400, 400, 400, 400, 400, 400, 400, 400, 415, 400, 400, 400,
        400, 400,
    ];
    assert_eq!(statuses, expected);
}

/// PI1: the good answers themselves, so that the comparison above is not between two empty ones.
#[tokio::test]
async fn pi1_b_the_good_answers() {
    let router = serve::<BothFormsModule>().await;
    let json = "application/json";
    for base in ["inferred", "explicit"] {
        let find_all = ask(&router, base, ("GET", "?page=2", "", "")).await;
        assert_eq!((find_all.0, find_all.2.as_str()), (200, "page 2"), "{base}");
        let body = r#"{"name":"tom","age":3}"#;
        let create = ask(&router, base, ("POST", "", json, body)).await;
        assert_eq!(create.0, 201, "{base}");
        let created: serde_json::Value = serde_json::from_str(&create.2).unwrap();
        assert_eq!(created, json!({ "name": "tom", "age": 3 }));
        let update = ask(&router, base, ("PUT", "/7", json, body)).await;
        assert_eq!(
            (update.0, update.2.as_str()),
            (200, "update 7 tom"),
            "{base}"
        );
    }
}

/// The path of this controller has a parameter of its own.
#[injectable]
struct ToysController;

#[controller("cats/:cat_id/toys")]
impl ToysController {
    /// Reads the path of the controller and the query.
    #[get]
    fn find_all(&self, cat_id: u8, filter: Filter) -> String {
        format!("{cat_id} {}", filter.page)
    }

    /// Reads both paths, in another order, and the body.
    #[put(":kind")]
    fn update(&self, mut dto: CatDto, kind: String, cat_id: u8) -> CatDto {
        dto.name = format!("{} {kind} {cat_id}", dto.name);
        dto
    }

    /// Has an attribute on one parameter, so the other one is the body.
    #[post]
    fn create(&self, cat_id: u8, dto: CatDto, #[query("notify")] notify: bool) -> String {
        format!("{cat_id} {} {notify}", dto.name)
    }
}

/// A module with the controller above.
#[module(controllers = [ToysController])]
struct ToysModule;

/// PI2, PI3: the parameters of the path of the controller are found by name, an explicit attribute on one parameter
/// leaves the body to the other, and a wrong type is a 400.
#[tokio::test]
async fn pi2_pi3_names_and_explicit_attributes() {
    let router = serve::<ToysModule>().await;
    let body = r#"{"name":"ball","age":1}"#;
    let list = call("GET", "/cats/3/toys?page=2").send(&router).await;
    assert_eq!(list.plain(), (200, "3 2"));
    let create = call("POST", "/cats/3/toys?notify=true")
        .body("application/json", body)
        .send(&router)
        .await;
    assert_eq!(create.plain(), (201, "3 ball true"));
    let put = call("PUT", "/cats/3/toys/red")
        .body("application/json", body)
        .send(&router)
        .await;
    assert_eq!(put.json(), (200, json!({ "name": "ball red 3", "age": 1 })));
    assert_eq!(
        call("GET", "/cats/tom/toys?page=2")
            .send(&router)
            .await
            .status,
        400
    );
}

/// A service that the test replaces.
pub struct Greeter(&'static str);

/// Answers from the service, with an inferred path parameter.
#[injectable]
struct GreetController {
    greeter: Arc<Greeter>,
}

#[controller("greet")]
impl GreetController {
    /// Greets by name.
    #[get(":name")]
    fn greet(&self, name: String) -> String {
        format!("{} {name}", self.greeter.0)
    }
}

/// The controller and the service.
#[module(
    controllers = [GreetController],
    providers = [{ provide: Greeter, use_value: Greeter("hello") }],
)]
struct GreetModule;

/// PI4: a handler with inferred parameters behaves the same in a testing module with an override.
#[tokio::test]
async fn pi4_inferred_handler_with_an_override() {
    let module = Test::create_testing_module::<GreetModule>()
        .override_provider::<Greeter>()
        .use_value(Arc::new(Greeter("hi")))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let answer = request(&app).get("/greet/tom").send().await.unwrap();
    assert_eq!(
        (answer.status, answer.text()),
        (StatusCode::OK, "hi tom".to_owned())
    );
}

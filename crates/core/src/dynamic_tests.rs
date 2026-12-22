//! Generic modules, decorators and routes for every method, wired by hand (groups DM, CD and SM of the design notes).
//!
//! The scopes are written the way `#[module]` writes them: one struct per module with its imports and cells, one
//! `Resolve` implementation for the imports and one for each own provider. DM1-c depends on that shape.

use std::{
    cell::RefCell,
    marker::PhantomData,
    sync::{Arc, Mutex},
};

use pravel_common::{
    ArgumentsHost, Body, BoxFuture, CanActivate, Exception, ExecutionContext, HeaderMap,
    HttpRequest, Metadata, MetadataKey, Method, OnApplicationShutdown, OnModuleInit, Result,
    ShutdownSignal, StatusCode,
};
use tokio::net::TcpListener;

use crate::{
    __private::*,
    AppError, ApplicationContext, CompiledRoute, Controller, ControllerBuilder, Decorators, Export,
    Factory, HttpAdapter, HttpRoutes, Identity, Import, Injectable, Module, ModuleBuilder,
    ModuleDepth, ModuleOptions, OptionsModule, Own, ProviderCell, Resolve, RouteBuilder,
    ServeOptions,
    compiler::{RouteSettings, compile_routes},
    dependency_depth, inject, module_name,
    pipeline::Enhancers,
    route::Trigger,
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

/// Returns how many events of the log equal `event`.
fn count(log: &[String], event: &str) -> usize {
    log.iter().filter(|entry| *entry == event).count()
}

// ---------------------------------------------------------------------------------------------------------------
// A configurable database module, by hand (spec 1.4), and its options.

/// What the database module reads from its options.
struct DbConfig {
    url: String,
}

/// Settings of the application, which `ReportingDb` reads.
struct Config {
    reporting_url: String,
}

/// Exports `Config`. Imported by the root and by `ReportingDb`.
struct ConfigModule {
    config: Arc<Config>,
}

impl Module for ConfigModule {
    type Imports = ();

    /// Records the creation. Never fails.
    async fn create((): ()) -> Result<Self> {
        record("create ConfigModule");
        Ok(Self {
            config: Arc::new(Config {
                reporting_url: "postgres://localhost/reports".to_owned(),
            }),
        })
    }
}

impl Export<Config> for ConfigModule {
    /// Returns the configuration.
    fn export(&self) -> Arc<Config> {
        self.config.clone()
    }
}

/// Options of the main database: fixed (`forRoot`).
struct MainDb;

impl ModuleOptions for MainDb {
    type Options = DbConfig;
    type Imports = ();

    /// Records the call and returns a fixed URL.
    async fn create((): ()) -> Result<DbConfig> {
        record("create MainDb options");
        Ok(DbConfig {
            url: "postgres://localhost/main".to_owned(),
        })
    }
}

/// Options of the reporting database, read from `Config` (`forRootAsync`).
struct ReportingDb;

impl ModuleOptions for ReportingDb {
    type Options = DbConfig;
    type Imports = (Arc<ConfigModule>,);

    /// Records the call and reads the URL from the configuration.
    async fn create((config,): (Arc<ConfigModule>,)) -> Result<DbConfig> {
        record("create ReportingDb options");
        Ok(DbConfig {
            url: config.get::<Config>().reporting_url.clone(),
        })
    }
}

/// Options that cannot be built.
struct BrokenDb;

impl ModuleOptions for BrokenDb {
    type Options = DbConfig;
    type Imports = ();

    /// Always fails.
    async fn create((): ()) -> Result<DbConfig> {
        Err(Exception::from(std::io::Error::other(
            "options are not available",
        )))
    }
}

/// Options with an empty URL, which the database refuses.
struct Primary;

impl ModuleOptions for Primary {
    type Options = DbConfig;
    type Imports = ();

    /// Returns an empty URL.
    async fn create((): ()) -> Result<DbConfig> {
        Ok(DbConfig { url: String::new() })
    }
}

/// The database configured by `O`.
struct Database<O> {
    url: String,
    marker: PhantomData<fn() -> O>,
}

impl<O: ModuleOptions<Options = DbConfig>> Injectable for Database<O> {
    type Dependencies = (Arc<DbConfig>,);

    /// Records the creation. Fails when the URL is empty.
    async fn inject((config,): Self::Dependencies) -> Result<Self> {
        if config.url.is_empty() {
            return Err(Exception::from(std::io::Error::other("the URL is empty")));
        }
        record(format!("create {}", module_name::<Self>()));
        Ok(Self {
            url: config.url.clone(),
            marker: PhantomData,
        })
    }
}

impl<O: ModuleOptions<Options = DbConfig>> OnModuleInit for Database<O> {
    /// Records the call, named with the marker. Never fails.
    async fn on_module_init(&self) -> Result<()> {
        record(format!("init {}", module_name::<Self>()));
        Ok(())
    }
}

impl<O: ModuleOptions<Options = DbConfig>> OnApplicationShutdown for Database<O> {
    /// Records the call, named with the marker. Never fails.
    async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
        record(format!("shutdown {}", module_name::<Self>()));
        Ok(())
    }
}

/// Providers visible inside `DbModule<O>` while it is created.
struct DbScope<O: ModuleOptions<Options = DbConfig>> {
    options: Arc<OptionsModule<O>>,
    database: ProviderCell<Database<O>>,
}

impl<O, T> Resolve<T, Import<0>> for DbScope<O>
where
    O: ModuleOptions<Options = DbConfig>,
    T: ?Sized + Send + Sync + 'static,
    OptionsModule<O>: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what `OptionsModule<O>` exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.options.get::<T>())))
    }
}

impl<O: ModuleOptions<Options = DbConfig>> Resolve<Database<O>, Own> for DbScope<O> {
    const DEPTH: usize = dependency_depth::<<Database<O> as Injectable>::Dependencies, Self, _>();

    /// Returns the shared database, creating it on first use.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<Database<O>>>> {
        Box::pin(async move {
            let create = async { Ok(Arc::new(inject::<Database<O>, _, _>(self).await?)) };
            self.database.get_or_init(create).await
        })
    }
}

/// The database module, configured by `O`.
struct DbModule<O: ModuleOptions<Options = DbConfig>> {
    database: Arc<Database<O>>,
}

impl<O: ModuleOptions<Options = DbConfig>> Module for DbModule<O> {
    type Imports = (Arc<OptionsModule<O>>,);
    const IMPORT_CYCLE_CHECK: usize =
        <OptionsModule<O> as ModuleDepth>::DEPTH + <DbScope<O> as Resolve<Database<O>, Own>>::DEPTH;

    /// Creates the database from the options. Fails when it refuses them.
    async fn create((options,): Self::Imports) -> Result<Self> {
        let scope = DbScope::<O> {
            options,
            database: ProviderCell::new(),
        };
        let database = <DbScope<O> as Resolve<Database<O>, Own>>::resolve(&scope).await?;
        Ok(Self { database })
    }

    /// Finds the hooks of the database, as `#[module]` does.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        let probe = &HookProbe(&self.database);
        probe.__pravel_detect_on_module_init(module);
        probe.__pravel_detect_on_application_shutdown(module);
    }
}

impl<O: ModuleOptions<Options = DbConfig>> Export<Database<O>> for DbModule<O> {
    /// Returns the database.
    fn export(&self) -> Arc<Database<O>> {
        self.database.clone()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Importers of the database module: a concrete one and a generic one.

/// Needs both databases.
struct Report {
    urls: [String; 2],
}

impl Injectable for Report {
    type Dependencies = (Arc<Database<MainDb>>, Arc<Database<ReportingDb>>);

    /// Keeps both URLs.
    async fn inject((main, reporting): Self::Dependencies) -> Result<Self> {
        Ok(Self {
            urls: [main.url.clone(), reporting.url.clone()],
        })
    }
}

/// Providers visible inside `AppModule` while it is created.
struct AppScope {
    main: Arc<DbModule<MainDb>>,
    reporting: Arc<DbModule<ReportingDb>>,
    report: ProviderCell<Report>,
}

impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for AppScope
where
    DbModule<MainDb>: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what the main database module exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.main.get::<T>())))
    }
}

impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<1>> for AppScope
where
    DbModule<ReportingDb>: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what the reporting database module exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.reporting.get::<T>())))
    }
}

impl Resolve<Report, Own> for AppScope {
    const DEPTH: usize = dependency_depth::<<Report as Injectable>::Dependencies, Self, _>();

    /// Returns the shared report, creating it on first use.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<Report>>> {
        Box::pin(async move {
            let create = async { Ok(Arc::new(inject::<Report, _, _>(self).await?)) };
            self.report.get_or_init(create).await
        })
    }
}

/// Root module with two databases, which also imports the configuration the second one reads.
struct AppModule {
    report: Arc<Report>,
    main: Arc<Database<MainDb>>,
    reporting: Arc<Database<ReportingDb>>,
}

impl Module for AppModule {
    type Imports = (
        Arc<DbModule<MainDb>>,
        Arc<DbModule<ReportingDb>>,
        Arc<ConfigModule>,
    );

    /// Creates the report from both databases.
    async fn create((main, reporting, _config): Self::Imports) -> Result<Self> {
        let scope = AppScope {
            main: main.clone(),
            reporting: reporting.clone(),
            report: ProviderCell::new(),
        };
        let report = <AppScope as Resolve<Report, Own>>::resolve(&scope).await?;
        Ok(Self {
            report,
            main: main.get(),
            reporting: reporting.get(),
        })
    }
}

impl Export<Report> for AppModule {
    /// Returns the report.
    fn export(&self) -> Arc<Report> {
        self.report.clone()
    }
}

impl Export<Database<MainDb>> for AppModule {
    /// Returns the main database.
    fn export(&self) -> Arc<Database<MainDb>> {
        self.main.clone()
    }
}

impl Export<Database<ReportingDb>> for AppModule {
    /// Returns the reporting database.
    fn export(&self) -> Arc<Database<ReportingDb>> {
        self.reporting.clone()
    }
}

/// Reads the database of the marker it is generic over.
struct Lookup<O> {
    url: String,
    marker: PhantomData<fn() -> O>,
}

impl<O: ModuleOptions<Options = DbConfig>> Injectable for Lookup<O> {
    type Dependencies = (Arc<Database<O>>,);

    /// Keeps the URL of the database.
    async fn inject((database,): Self::Dependencies) -> Result<Self> {
        Ok(Self {
            url: database.url.clone(),
            marker: PhantomData,
        })
    }
}

/// Providers visible inside `Mirror<O>` while it is created.
struct MirrorScope<O: ModuleOptions<Options = DbConfig>> {
    database: Arc<DbModule<O>>,
    lookup: ProviderCell<Lookup<O>>,
}

impl<O, T> Resolve<T, Import<0>> for MirrorScope<O>
where
    O: ModuleOptions<Options = DbConfig>,
    T: ?Sized + Send + Sync + 'static,
    DbModule<O>: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what the database module exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.database.get::<T>())))
    }
}

impl<O: ModuleOptions<Options = DbConfig>> Resolve<Lookup<O>, Own> for MirrorScope<O> {
    const DEPTH: usize = dependency_depth::<<Lookup<O> as Injectable>::Dependencies, Self, _>();

    /// Returns the shared lookup, creating it on first use.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<Lookup<O>>>> {
        Box::pin(async move {
            let create = async { Ok(Arc::new(inject::<Lookup<O>, _, _>(self).await?)) };
            self.lookup.get_or_init(create).await
        })
    }
}

/// A module generic over the marker that imports a generic module.
struct Mirror<O: ModuleOptions<Options = DbConfig>> {
    lookup: Arc<Lookup<O>>,
}

impl<O: ModuleOptions<Options = DbConfig>> Module for Mirror<O> {
    type Imports = (Arc<DbModule<O>>,);
    const IMPORT_CYCLE_CHECK: usize =
        <DbModule<O> as ModuleDepth>::DEPTH + <MirrorScope<O> as Resolve<Lookup<O>, Own>>::DEPTH;

    /// Creates the lookup from the database of the imported module.
    async fn create((database,): Self::Imports) -> Result<Self> {
        let scope = MirrorScope::<O> {
            database,
            lookup: ProviderCell::new(),
        };
        let lookup = <MirrorScope<O> as Resolve<Lookup<O>, Own>>::resolve(&scope).await?;
        Ok(Self { lookup })
    }
}

impl<O: ModuleOptions<Options = DbConfig>> Export<Lookup<O>> for Mirror<O> {
    /// Returns the lookup.
    fn export(&self) -> Arc<Lookup<O>> {
        self.lookup.clone()
    }
}

/// Exports what `OptionsModule<MainDb>` exports, through a scope written for the concrete marker.
struct ConcreteScope {
    options: Arc<OptionsModule<MainDb>>,
}

impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<0>> for ConcreteScope
where
    OptionsModule<MainDb>: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what the options module exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.options.get::<T>())))
    }
}

/// Root module with only the options of `O`.
struct OptionsRoot<O: ModuleOptions> {
    options: Arc<OptionsModule<O>>,
}

impl<O: ModuleOptions> Module for OptionsRoot<O> {
    type Imports = (Arc<OptionsModule<O>>,);

    /// Keeps the options module.
    async fn create((options,): Self::Imports) -> Result<Self> {
        Ok(Self { options })
    }
}

impl<O: ModuleOptions> Export<O::Options> for OptionsRoot<O> {
    /// Returns what the options module exports.
    fn export(&self) -> Arc<O::Options> {
        self.options.get::<O::Options>()
    }
}

/// Reads whatever options the marker has, without the module naming their type.
struct Raw<O: ModuleOptions> {
    marker: PhantomData<fn() -> O>,
}

impl<O: ModuleOptions> Injectable for Raw<O> {
    type Dependencies = (Arc<O::Options>,);

    /// Records the creation. Never fails.
    async fn inject(_options: Self::Dependencies) -> Result<Self> {
        record("create Raw");
        Ok(Self {
            marker: PhantomData,
        })
    }
}

/// Providers visible inside `RawModule<O>` while it is created, for any `O: ModuleOptions`.
struct RawScope<O: ModuleOptions> {
    options: Arc<OptionsModule<O>>,
    raw: ProviderCell<Raw<O>>,
}

impl<O, T> Resolve<T, Import<0>> for RawScope<O>
where
    O: ModuleOptions,
    T: ?Sized + Send + Sync + 'static,
    OptionsModule<O>: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what `OptionsModule<O>` exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.options.get::<T>())))
    }
}

impl<O: ModuleOptions> Resolve<Raw<O>, Own> for RawScope<O> {
    const DEPTH: usize = dependency_depth::<<Raw<O> as Injectable>::Dependencies, Self, _>();

    /// Returns the shared provider, creating it on first use.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<Raw<O>>>> {
        Box::pin(async move {
            let create = async { Ok(Arc::new(inject::<Raw<O>, _, _>(self).await?)) };
            self.raw.get_or_init(create).await
        })
    }
}

/// A module generic over any marker, whose provider takes `Arc<O::Options>`.
struct RawModule<O: ModuleOptions> {
    raw: Arc<Raw<O>>,
}

impl<O: ModuleOptions> Module for RawModule<O> {
    type Imports = (Arc<OptionsModule<O>>,);

    /// Creates the provider from the options.
    async fn create((options,): Self::Imports) -> Result<Self> {
        let scope = RawScope::<O> {
            options,
            raw: ProviderCell::new(),
        };
        let raw = <RawScope<O> as Resolve<Raw<O>, Own>>::resolve(&scope).await?;
        Ok(Self { raw })
    }
}

impl<O: ModuleOptions> Export<Raw<O>> for RawModule<O> {
    /// Returns the provider.
    fn export(&self) -> Arc<Raw<O>> {
        self.raw.clone()
    }
}

/// Creates an application context without HTTP. Panics when it fails.
async fn start<M: Module>() -> ApplicationContext<M> {
    Factory::create_application_context().await.unwrap()
}

/// Returns the module name and error text of a failed creation of `M`. Panics when it succeeds.
async fn creation_error<M: Module>() -> (&'static str, String) {
    match Factory::create_application_context::<M>().await.err() {
        Some(AppError::Module { module, source }) => (module, source.to_string()),
        other => panic!("expected a module error, got {other:?}"),
    }
}

/// DM1-a, DM6-a: a database module with fixed options reads them and creates its database once.
#[tokio::test]
async fn dm1_a_dm6_a_fixed_options_reach_the_database() {
    /// Root that imports one database module.
    struct Single(Arc<DbModule<MainDb>>);
    impl Module for Single {
        type Imports = (Arc<DbModule<MainDb>>,);
        /// Keeps the module.
        async fn create((database,): Self::Imports) -> Result<Self> {
            Ok(Self(database))
        }
    }
    impl Export<Database<MainDb>> for Single {
        /// Returns the database of the imported module.
        fn export(&self) -> Arc<Database<MainDb>> {
            self.0.get()
        }
    }
    let mut context = start::<Single>().await;
    let database = context.get::<Database<MainDb>>();
    assert_eq!(database.url, "postgres://localhost/main");
    context.close().await.unwrap();
    let log = take_log();
    assert_eq!(count(&log, "create MainDb options"), 1);
    assert_eq!(count(&log, "create Database<MainDb>"), 1);
}

/// DM1-b: options built from an imported module read its export, and a module imported twice is created once.
#[tokio::test]
async fn dm1_b_options_read_an_imported_module() {
    let mut context = start::<AppModule>().await;
    let database = context.get::<Database<ReportingDb>>();
    assert_eq!(database.url, "postgres://localhost/reports");
    context.close().await.unwrap();
    assert_eq!(count(&take_log(), "create ConfigModule"), 1);
}

/// DM1-c: `OptionsModule<O>` exports `O::Options` through the associated type, and scopes shaped like the ones
/// `#[module]` writes resolve it: a generic importer, a concrete importer and a generic importer of an importer.
#[tokio::test]
async fn dm1_c_options_export_resolves_in_every_scope() {
    // The generic scope of `DbModule<O>` read `Arc<DbConfig>` from `OptionsModule<O>`: `Database<O>` has it.
    let mut context = start::<Mirror<ReportingDb>>().await;
    assert_eq!(
        context.get::<Lookup<ReportingDb>>().url,
        "postgres://localhost/reports"
    );
    context.close().await.unwrap();
    take_log();

    // A scope written for one marker.
    let scope = ConcreteScope {
        options: Arc::new(OptionsModule::<MainDb>::create(()).await.unwrap()),
    };
    let config = <ConcreteScope as Resolve<DbConfig, Import<0>>>::resolve(&scope)
        .await
        .unwrap();
    assert_eq!(config.url, "postgres://localhost/main");

    // A module that only knows `O: ModuleOptions` and asks for `Arc<O::Options>`.
    let mut context = start::<RawModule<MainDb>>().await;
    let _ = context.get::<Raw<MainDb>>();
    context.close().await.unwrap();
    assert_eq!(count(&take_log(), "create Raw"), 1);

    // The options module as the root, for the marker of the application.
    let mut context = start::<OptionsRoot<MainDb>>().await;
    assert_eq!(context.get::<DbConfig>().url, "postgres://localhost/main");
    context.close().await.unwrap();
}

/// DM1-d, DM-R1: failing options abort the creation, name the options module with its marker, and no provider of
/// the database module was created. A successful run builds the options before the database.
#[tokio::test]
async fn dm1_d_failing_options_name_the_options_module() {
    /// Root that imports the database module of the broken options.
    struct Broken(#[allow(dead_code)] Arc<DbModule<BrokenDb>>);
    impl Module for Broken {
        type Imports = (Arc<DbModule<BrokenDb>>,);
        /// Keeps the module.
        async fn create((database,): Self::Imports) -> Result<Self> {
            Ok(Self(database))
        }
    }
    let (module, source) = creation_error::<Broken>().await;
    assert_eq!(module, "OptionsModule<BrokenDb>");
    assert_eq!(source, "options are not available");
    assert!(take_log().is_empty());

    let context = start::<AppModule>().await;
    drop(context);
    let log = take_log();
    let options = log
        .iter()
        .position(|event| event == "create MainDb options");
    let database = log
        .iter()
        .position(|event| event == "create Database<MainDb>");
    assert!(options < database);
}

/// DM2-a: two markers give two databases, each with its own URL.
#[tokio::test]
async fn dm2_a_two_markers_two_instances() {
    let context = start::<AppModule>().await;
    assert_eq!(
        context.get::<Database<MainDb>>().url,
        "postgres://localhost/main"
    );
    assert_eq!(
        context.get::<Database<ReportingDb>>().url,
        "postgres://localhost/reports"
    );
    assert_eq!(
        context.get::<Report>().urls,
        ["postgres://localhost/main", "postgres://localhost/reports"]
    );
    assert_eq!(count(&take_log(), "create MainDb options"), 1);
}

/// DM2-b: the same marker imported by two modules is one instance.
#[tokio::test]
async fn dm2_b_one_marker_imported_twice_is_one_instance() {
    /// Imports `Mirror` of the main database.
    struct Left(#[allow(dead_code)] Arc<Mirror<MainDb>>);
    impl Module for Left {
        type Imports = (Arc<Mirror<MainDb>>,);
        /// Keeps the module.
        async fn create((mirror,): Self::Imports) -> Result<Self> {
            Ok(Self(mirror))
        }
    }
    /// Imports the database module of the main database directly, and `Left`.
    struct Both(Arc<DbModule<MainDb>>);
    impl Module for Both {
        type Imports = (Arc<DbModule<MainDb>>, Arc<Left>);
        /// Keeps the database module.
        async fn create((database, _left): Self::Imports) -> Result<Self> {
            Ok(Self(database))
        }
    }
    impl Export<Database<MainDb>> for Both {
        /// Returns the database.
        fn export(&self) -> Arc<Database<MainDb>> {
            self.0.get()
        }
    }
    let context = start::<Both>().await;
    let _ = context.get::<Database<MainDb>>();
    let log = take_log();
    assert_eq!(count(&log, "create MainDb options"), 1);
    assert_eq!(count(&log, "create Database<MainDb>"), 1);
}

/// DM3-a, DM-R3: the hooks of each instance run once, in the order of the modules, and name their marker.
#[tokio::test]
async fn dm3_a_hooks_run_once_per_instance() {
    let mut context = start::<AppModule>().await;
    let log = take_log();
    let init: Vec<_> = log
        .iter()
        .filter(|event| event.starts_with("init "))
        .collect();
    assert_eq!(
        init,
        ["init Database<MainDb>", "init Database<ReportingDb>"]
    );
    context.close().await.unwrap();
    let shutdown = take_log();
    assert_eq!(
        shutdown,
        [
            "shutdown Database<ReportingDb>",
            "shutdown Database<MainDb>"
        ]
    );
}

/// DM3-b: a failing instance is named with its marker, so that the other one is not blamed.
#[tokio::test]
async fn dm3_b_failing_instance_is_named() {
    /// Root that imports the database module of the primary options.
    struct Failing(#[allow(dead_code)] Arc<DbModule<Primary>>);
    impl Module for Failing {
        type Imports = (Arc<DbModule<Primary>>,);
        /// Keeps the module.
        async fn create((database,): Self::Imports) -> Result<Self> {
            Ok(Self(database))
        }
    }
    let (module, source) = creation_error::<Failing>().await;
    assert_eq!(module, "DbModule<Primary>");
    assert_eq!(source, "the URL is empty");
    let error = Factory::create_application_context::<Failing>()
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("DbModule<Primary>"), "{error}");
}

// ---------------------------------------------------------------------------------------------------------------
// Controllers in a generic module.

/// Controller of the generic module, not generic itself.
struct PlainCats;

impl PlainCats {
    /// Answers nothing.
    async fn list(self: Arc<Self>) -> Result<()> {
        Ok(())
    }
}

impl Controller for PlainCats {
    type Injectables = ();

    /// Declares one GET route.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("cats").route(RouteBuilder::get("").handler(Self::list))
    }
}

/// Controller generic over the marker.
struct MarkedCats<O>(PhantomData<fn() -> O>);

impl<O: Send + Sync + 'static> MarkedCats<O> {
    /// Answers nothing.
    async fn list(self: Arc<Self>) -> Result<()> {
        Ok(())
    }
}

impl<O: Send + Sync + 'static> Controller for MarkedCats<O> {
    type Injectables = ();

    /// Declares one GET route.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("marked").route(RouteBuilder::get("").handler(Self::list))
    }
}

/// A module generic over a marker that has two controllers.
struct Feature<O> {
    plain: Arc<PlainCats>,
    marked: Arc<MarkedCats<O>>,
}

impl<O: Send + Sync + 'static> Module for Feature<O> {
    type Imports = ();

    /// Creates the controllers.
    async fn create((): ()) -> Result<Self> {
        Ok(Self {
            plain: Arc::new(PlainCats),
            marked: Arc::new(MarkedCats(PhantomData)),
        })
    }

    /// Registers the controllers.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.plain, ());
        module.controller(&self.marked, ());
    }
}

/// Marker without behaviour.
struct One;

/// Another marker without behaviour.
struct Two;

/// Root of one instance of the generic module.
struct SingleFeature(#[allow(dead_code)] Arc<Feature<One>>);

impl Module for SingleFeature {
    type Imports = (Arc<Feature<One>>,);

    /// Keeps the module.
    async fn create((feature,): Self::Imports) -> Result<Self> {
        Ok(Self(feature))
    }
}

/// Root of two instances of the generic module.
struct TwoFeatures(#[allow(dead_code)] (Arc<Feature<One>>, Arc<Feature<Two>>));

impl Module for TwoFeatures {
    type Imports = (Arc<Feature<One>>, Arc<Feature<Two>>);

    /// Keeps the modules.
    async fn create(imports: Self::Imports) -> Result<Self> {
        Ok(Self(imports))
    }
}

/// HTTP adapter that keeps the routes it is given, so that a test can read them after `init`.
struct Recording(Arc<Mutex<Vec<String>>>);

impl HttpAdapter for Recording {
    type Service = ();

    /// Keeps `METHOD path` of every route.
    fn build(self, routes: HttpRoutes) -> Result<(), AppError> {
        let mut seen = self.0.lock().unwrap();
        seen.extend(routes.routes.iter().map(describe));
        Ok(())
    }

    /// Never serves.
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

/// Writes a route as `METHOD path`.
fn describe(route: &CompiledRoute) -> String {
    format!("{} {}", route.method(), route.path())
}

/// Creates an application with the recording adapter and initializes it. Returns the routes or the error.
async fn routes_of<M: Module>() -> Result<Vec<String>, AppError> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut app = Factory::create_with_adapter::<M, _>(Recording(seen.clone())).await?;
    app.init().await?;
    app.close().await?;
    let routes = seen.lock().unwrap().clone();
    Ok(routes)
}

/// DM5-a: a controller in a generic module has its routes registered once for one instance, and a controller
/// that is generic itself is named without its marker, as `getClass().name` is.
#[tokio::test]
async fn dm5_a_one_instance_registers_routes_once() {
    assert_eq!(
        routes_of::<SingleFeature>().await.unwrap(),
        ["GET /cats", "GET /marked"]
    );
    let mut module = ModuleBuilder::new::<Feature<One>>();
    module.controller(&Arc::new(MarkedCats::<One>(PhantomData)), ());
    assert_eq!(module.controllers[0].class.name(), "MarkedCats");
}

/// DM5-b: two instances list the same controller type twice, which is a duplicate route, as in two modules.
#[tokio::test]
async fn dm5_b_two_instances_duplicate_the_routes() {
    let error = routes_of::<TwoFeatures>().await.err().unwrap();
    assert!(
        matches!(error, AppError::DuplicateRoute { ref path, .. } if path == "/cats"),
        "{error}"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Decorators.

/// Key that decorators set.
static LEVEL: MetadataKey<u32> = MetadataKey::new("level");

/// Guard that records its name and what it reads from the metadata of the handler and of the class.
struct Named(&'static str);

impl CanActivate for Named {
    /// Records the name, then the values of `LEVEL` of the handler and of the class.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let handler = ctx.get_handler().metadata().get(&LEVEL);
        let class = ctx.get_class().metadata().get(&LEVEL);
        record(format!(
            "guard {} handler={handler:?} class={class:?}",
            self.0
        ));
        Ok(true)
    }
}

/// Controller with one route, whose decorators the test chooses.
struct Decorated;

impl Decorated {
    /// Records that the handler ran.
    async fn run(self: Arc<Self>) -> Result<()> {
        record("handler");
        Ok(())
    }
}

impl Controller for Decorated {
    type Injectables = Box<dyn Fn() -> ControllerBuilder<Decorated> + Send + Sync>;

    /// Lets the test build the controller.
    fn routes(injectables: Self::Injectables) -> ControllerBuilder<Self> {
        injectables()
    }
}

/// Module without anything, as the owner of a controller.
struct Empty;

impl Module for Empty {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }
}

/// Compiles the controller of `build` and returns its routes.
fn compile(
    build: impl Fn() -> ControllerBuilder<Decorated> + Send + Sync + 'static,
) -> Result<Vec<CompiledRoute>, AppError> {
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Decorated), Box::new(build));
    Ok(compile_routes(
        &[module],
        &[],
        &Enhancers::default(),
        &RouteSettings::default(),
    )?
    .routes)
}

/// Sends a request for the path of `route`, with its method, and returns what was recorded.
async fn run(route: &CompiledRoute) -> Vec<String> {
    take_log();
    let uri = route.path().parse().unwrap();
    let request = HttpRequest::new(
        route.method().clone(),
        uri,
        HeaderMap::new(),
        Vec::new(),
        Body::empty(),
        0,
    );
    route.dispatch_http(ArgumentsHost::http(request)).await;
    take_log()
}

/// Runs the first route of `routes` and returns what was recorded.
async fn run_first(routes: &[CompiledRoute]) -> Vec<String> {
    run(&routes[0]).await
}

/// CD1-a: a decorated route runs the guard of the decorators, which reads their metadata from the handler.
#[tokio::test]
async fn cd1_a_route_decorators_apply_guard_and_metadata() {
    let routes = compile(|| {
        let decorators = Decorators::new()
            .use_guards(Named("a"))
            .set_metadata(&LEVEL, 1);
        ControllerBuilder::new("x").route(
            RouteBuilder::get("")
                .apply(decorators)
                .handler(Decorated::run),
        )
    })
    .unwrap();
    assert_eq!(
        run_first(&routes).await,
        ["guard a handler=Some(1) class=None", "handler"]
    );
}

/// CD1-b, CD-R3: decorators on the controller put their guard before the guard of the method, and set metadata of
/// the class; a value replaces one set earlier for the same key.
#[tokio::test]
async fn cd1_b_controller_decorators_come_first() {
    let routes = compile(|| {
        let decorators = Decorators::new()
            .use_guards(Named("controller"))
            .set_metadata(&LEVEL, 2);
        ControllerBuilder::new("x")
            .set_metadata(&LEVEL, 1)
            .apply(decorators)
            .route(
                RouteBuilder::get("")
                    .use_guards(Named("method"))
                    .handler(Decorated::run),
            )
    })
    .unwrap();
    assert_eq!(
        run_first(&routes).await,
        [
            "guard controller handler=None class=Some(2)",
            "guard method handler=None class=Some(2)",
            "handler",
        ]
    );
}

/// CD1-c: a set applied inside a set keeps its own order, after the entries added before it and before those added
/// after it; the same holds on a route, whose metadata also follows the order of the calls.
#[tokio::test]
async fn cd1_c_nested_sets_keep_their_order() {
    let routes = compile(|| {
        let inner = Decorators::new()
            .use_guards(Named("inner 1"))
            .use_guards(Named("inner 2"))
            .set_metadata(&LEVEL, 5);
        let outer = Decorators::new()
            .use_guards(Named("outer 1"))
            .apply(inner)
            .use_guards(Named("outer 2"))
            .set_metadata(&LEVEL, 3);
        ControllerBuilder::new("x").route(
            RouteBuilder::get("")
                .use_guards(Named("before"))
                .apply(outer)
                .use_guards(Named("after"))
                .handler(Decorated::run),
        )
    })
    .unwrap();
    let log = run_first(&routes).await;
    let names: Vec<_> = log
        .iter()
        .map(|event| event.split(" handler").next())
        .collect();
    assert_eq!(
        names,
        [
            Some("guard before"),
            Some("guard outer 1"),
            Some("guard inner 1"),
            Some("guard inner 2"),
            Some("guard outer 2"),
            Some("guard after"),
            Some("handler"),
        ]
    );
    // The metadata of the outer set was set after the inner set was applied, so it wins.
    assert!(
        log.first()
            .is_some_and(|event| event.contains("handler=Some(3)"))
    );
}

/// CD1-c: `Decorators` carries every kind of enhancer, in the order they were added.
#[test]
fn cd1_c_decorators_hold_every_kind() {
    let decorators = Decorators::new()
        .use_guards(Named("g"))
        .use_interceptors(Passing)
        .use_pipes(Identity)
        .use_filters(Catching);
    assert_eq!(decorators.enhancers.guards.len(), 1);
    assert_eq!(decorators.enhancers.interceptors.len(), 1);
    assert_eq!(decorators.enhancers.pipes.len(), 1);
    assert_eq!(decorators.enhancers.filters.len(), 1);
    let mut metadata = Metadata::new();
    metadata.merge(decorators.metadata);
    assert_eq!(metadata.get(&LEVEL), None);
}

/// Interceptor that calls the next step.
struct Passing;

impl pravel_common::Interceptor for Passing {
    /// Calls the handler and returns its reply.
    async fn intercept(
        &self,
        _ctx: &ExecutionContext,
        next: pravel_common::CallHandler<'_>,
    ) -> Result<pravel_common::Reply> {
        next.handle().await
    }
}

/// Filter for every exception.
struct Catching;

impl pravel_common::ExceptionFilter for Catching {
    type Exception = Exception;

    /// Answers with a marker.
    async fn catch(&self, _: &Exception, _host: &ArgumentsHost) -> Result<pravel_common::Reply> {
        Ok(pravel_common::Reply::data("caught"))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Routes for every method.

/// Controller whose routes are listed by the test: each handler records its own name.
struct Methods;

impl Methods {
    /// Records the route that ran.
    async fn all(self: Arc<Self>) -> Result<()> {
        record("all");
        Ok(())
    }

    /// Records the route that ran.
    async fn get(self: Arc<Self>) -> Result<()> {
        record("get");
        Ok(())
    }

    /// Records the route that ran.
    async fn head(self: Arc<Self>) -> Result<()> {
        record("head");
        Ok(())
    }

    /// Records the route that ran.
    async fn options(self: Arc<Self>) -> Result<()> {
        record("options");
        Ok(())
    }
}

impl Controller for Methods {
    type Injectables = Vec<Wanted>;

    /// Declares the routes the test asks for.
    fn routes(wanted: Vec<Wanted>) -> ControllerBuilder<Self> {
        let mut controller = ControllerBuilder::new("");
        for route in wanted {
            let built = match route {
                Wanted::All(path) => RouteBuilder::all(path).handler(Self::all),
                Wanted::Get(path) => RouteBuilder::get(path).handler(Self::get),
                Wanted::Head(path) => RouteBuilder::head(path).handler(Self::head),
                Wanted::Options(path) => RouteBuilder::options(path).handler(Self::options),
            };
            controller = controller.route(built);
        }
        controller
    }
}

/// A route the test asks `Methods` for.
enum Wanted {
    All(&'static str),
    Get(&'static str),
    Head(&'static str),
    Options(&'static str),
}

/// Compiles the routes of `Methods` for `wanted`.
fn compile_methods(wanted: Vec<Wanted>) -> Result<Vec<CompiledRoute>, AppError> {
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Methods), wanted);
    Ok(compile_routes(
        &[module],
        &[],
        &Enhancers::default(),
        &RouteSettings::default(),
    )?
    .routes)
}

/// Runs the route for `method` and returns the name of the handler that answered, or `None` without a route.
async fn answered(routes: &[CompiledRoute], method: &Method, path: &str) -> Option<String> {
    let route = routes
        .iter()
        .find(|route| route.method() == method && route.path() == path)?;
    run(route).await.pop()
}

/// SM-R1: a route for every method becomes the seven routes GET, HEAD, POST, PUT, DELETE, PATCH and OPTIONS,
/// and any other method has none.
#[tokio::test]
async fn sm_r1_all_covers_seven_methods() {
    let routes = compile_methods(vec![Wanted::All("x")]).unwrap();
    let described: Vec<_> = routes.iter().map(describe).collect();
    assert_eq!(
        described,
        [
            "GET /x",
            "HEAD /x",
            "POST /x",
            "PUT /x",
            "DELETE /x",
            "PATCH /x",
            "OPTIONS /x"
        ]
    );
    for method in [
        Method::GET,
        Method::POST,
        Method::PATCH,
        Method::OPTIONS,
        Method::HEAD,
    ] {
        assert_eq!(
            answered(&routes, &method, "/x").await.as_deref(),
            Some("all")
        );
    }
    let propfind = Method::from_bytes(b"PROPFIND").unwrap();
    assert_eq!(answered(&routes, &propfind, "/x").await, None);
}

/// SM-R1: a route for every method answers with 200 for POST too, unlike a POST route.
#[test]
fn sm_r1_all_has_the_default_status_of_a_plain_route() {
    let status = |wanted: Vec<Wanted>| {
        let mut module = ModuleBuilder::new::<Empty>();
        module.controller(&Arc::new(Methods), wanted);
        match &module.controllers[0].routes[0].parts.trigger {
            Trigger::Http(http) => (http.method.clone(), http.status),
            Trigger::Transport { .. } => (None, StatusCode::IM_A_TEAPOT),
        }
    };
    assert_eq!(status(vec![Wanted::All("x")]), (None, StatusCode::OK));
    assert_eq!(
        status(vec![Wanted::Options("x")]),
        (Some(Method::OPTIONS), StatusCode::OK)
    );
}

/// SM-R2: a route of one method wins over a route for every method on the same path, wherever it is declared, and
/// the other methods still go to the route for every method. HEAD goes with the explicit GET route, so it has no
/// route of its own (SM-R3).
#[tokio::test]
async fn sm_r2_an_explicit_route_wins_over_all() {
    for wanted in [
        vec![Wanted::All("x"), Wanted::Get("x")],
        vec![Wanted::Get("x"), Wanted::All("x")],
    ] {
        let routes = compile_methods(wanted).unwrap();
        assert_eq!(routes.len(), 6);
        assert_eq!(
            answered(&routes, &Method::GET, "/x").await.as_deref(),
            Some("get")
        );
        assert_eq!(
            answered(&routes, &Method::POST, "/x").await.as_deref(),
            Some("all")
        );
        assert_eq!(answered(&routes, &Method::HEAD, "/x").await, None);
    }
}

/// SM-R2: two routes of one method on one path, and two routes for every method on one path, are duplicates.
#[test]
fn sm_r2_two_explicit_routes_are_still_a_duplicate() {
    let both = compile_methods(vec![Wanted::Get("x"), Wanted::Get("/x/")])
        .err()
        .unwrap();
    assert!(matches!(both, AppError::DuplicateRoute { ref method, .. } if method == Method::GET));
    let alls = compile_methods(vec![Wanted::All("x"), Wanted::All("x")])
        .err()
        .unwrap();
    assert!(
        matches!(alls, AppError::DuplicateRoute { ref method, .. } if method.as_str() == "ALL")
    );
    assert!(compile_methods(vec![Wanted::All("x"), Wanted::All("y")]).is_ok());
}

/// SM-R3: an explicit HEAD route on the path of a GET route is a route of its own, and answers HEAD.
#[tokio::test]
async fn sm_r3_an_explicit_head_route_is_kept() {
    let routes = compile_methods(vec![
        Wanted::Get("x"),
        Wanted::Head("x"),
        Wanted::Options("x"),
    ])
    .unwrap();
    let described: Vec<_> = routes.iter().map(describe).collect();
    assert_eq!(described, ["GET /x", "HEAD /x", "OPTIONS /x"]);
    assert_eq!(
        answered(&routes, &Method::HEAD, "/x").await.as_deref(),
        Some("head")
    );
    assert_eq!(
        answered(&routes, &Method::GET, "/x").await.as_deref(),
        Some("get")
    );
    assert_eq!(
        answered(&routes, &Method::OPTIONS, "/x").await.as_deref(),
        Some("options")
    );
}

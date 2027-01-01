//! `#[global]`: modules whose exports every module can inject. Needs the feature `global`.
#![cfg(feature = "global")]

mod common;

use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
};

use pravel::{HttpResponse, prelude::*};
use pravel_testing::Test;

thread_local! {
    /// How many databases a test has created.
    static CREATED: Cell<usize> = const { Cell::new(0) };
    /// The hooks that ran in a test.
    static JOURNAL: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Records a hook.
fn note(text: &'static str) -> Result<()> {
    JOURNAL.with_borrow_mut(|journal| journal.push(text));
    Ok(())
}

/// Configuration, global too.
#[injectable]
pub struct Config;

/// Module of the configuration.
#[module(providers = [Config], exports = [Config])]
#[global]
pub struct ConfigModule;

/// The global provider.
pub struct Database {
    name: &'static str,
}

#[injectable]
impl Database {
    /// Counts itself.
    fn new(_config: Arc<Config>) -> Self {
        CREATED.set(CREATED.get() + 1);
        Self { name: "main" }
    }

    /// Records the start.
    async fn on_module_init() -> Result<()> {
        note("database init")
    }

    /// Records the end.
    async fn on_module_destroy() -> Result<()> {
        note("database destroy")
    }
}

/// A trait that a global module provides.
pub trait Clock: Send + Sync {
    /// Returns the time.
    fn now(&self) -> u8;
}

impl Clock for Config {
    /// Returns a fixed time.
    fn now(&self) -> u8 {
        5
    }
}

/// GL5: a global module that imports another one, and has a provider of its own that uses both.
#[global]
#[module(
    imports = [ConfigModule],
    providers = [Database, { provide: dyn Clock, use_existing: Config }],
    exports = [Database, dyn Clock],
)]
pub struct DatabaseModule;

/// A guard, a middleware and an interceptor, each with the global provider.
macro_rules! user {
    ($($name:ident)+) => {$(
        /// Takes the global provider.
        #[injectable]
        pub struct $name {
            database: Arc<Database>,
        }
    )+};
}

user!(Service Guard Global Logger);

impl CanActivate for Guard {
    /// Allows calls when the provider is there.
    async fn can_activate(&self, _context: &ExecutionContext) -> Result<bool> {
        Ok(self.database.name == "main")
    }
}

impl CanActivate for Global {
    /// Allows calls when the provider is there.
    async fn can_activate(&self, _context: &ExecutionContext) -> Result<bool> {
        Ok(self.database.name == "main")
    }
}

impl Middleware for Logger {
    /// Calls the rest when the provider is there.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        assert_eq!(self.database.name, "main");
        Ok(next.run().await)
    }
}

/// Another name of the provider.
pub trait Store: Send + Sync {
    /// Returns the name.
    fn label(&self) -> &str;
}

impl Store for Database {
    /// Returns the name.
    fn label(&self) -> &str {
        self.name
    }
}

/// What a factory made.
pub struct Label(String);

/// Takes something from everywhere.
#[controller("cats")]
#[use_guards(Guard)]
impl Cats {
    fn constructor(
        database: Database,
        clock: dyn Clock,
        store: dyn Store,
        label: Label,
        service: Service,
    );

    /// Shows what came from the global modules.
    #[get]
    async fn find() -> String {
        let (one, two) = (&self.database, &self.service.database);
        assert!(Arc::ptr_eq(one, two));
        format!(
            "{} {} {} {}",
            one.name,
            self.clock.now(),
            self.store.label(),
            self.label.0
        )
    }
}

/// GL1: every place that can inject. It imports nothing.
#[module(
    controllers = [Cats],
    providers = [
        Service,
        Logger,
        { provide: dyn Store, use_existing: Database },
        { provide: Label, use_factory: |database: Arc<Database>| async move { Ok(Label(database.name.into())) }, inject: [Database] },
        { provide: APP_GUARD, use_class: Global },
    ],
    exports = [Service, Database],
    middleware = [{ apply: [Logger], for_routes: [Cats] }],
)]
pub struct CatsModule {
    database: Arc<Database>,
}

#[module]
impl CatsModule {
    /// Records the start, with the field.
    async fn on_module_init() -> Result<()> {
        assert_eq!(self.database.name, "main");
        note("cats init")
    }

    /// Records the end.
    async fn on_module_destroy() -> Result<()> {
        note("cats destroy")
    }
}

/// GL1, GL7: every place, in an application that does not list the global modules.
#[tokio::test]
async fn every_place() {
    let service = common::service::<CatsModule>().await;
    let answer = common::get(&service, "/cats").await;
    assert_eq!(answer, (StatusCode::OK, "main 5 main main".into()));
    assert_eq!(CREATED.take(), 1);
}

/// GL2, GL3, GL13: with imports in the root and in a feature there is one instance, which the root can export.
#[tokio::test]
async fn one_instance() {
    /// Imports the global module, which changes nothing.
    #[module(imports = [DatabaseModule], providers = [Service], exports = [Service])]
    struct FeatureModule;

    /// Lists it too.
    #[module(imports = [ConfigModule, DatabaseModule, FeatureModule], exports = [Database, Service])]
    struct AppModule;

    let app = Factory::create::<AppModule>().await.unwrap();
    let (database, service) = (app.get::<Database>(), app.get::<Service>());
    assert!(Arc::ptr_eq(&database, &service.database));
    assert_eq!(CREATED.take(), 1);
}

/// GL10: the hooks of a global module run first at the start and last at the end.
#[tokio::test]
async fn order_of_hooks() {
    let mut app = Factory::create::<CatsModule>().await.unwrap();
    app.init().await.unwrap();
    app.close().await.unwrap();
    assert_eq!(
        JOURNAL.take(),
        [
            "database init",
            "cats init",
            "cats destroy",
            "database destroy"
        ]
    );
}

/// A provider with a parameter, as one of another crate.
pub struct Repository<T>(PhantomData<fn() -> T>);

#[injectable]
impl<T: 'static> Repository<T> {
    /// Creates the repository.
    fn new() -> Self {
        Self(PhantomData)
    }
}

/// Generic module, which cannot be global.
#[module(providers = [Repository<T>], exports = [Repository<T>])]
pub struct RepositoryModule<T: 'static>;

/// GL11: the global module around it, which exports what it only imports.
#[global]
#[module(imports = [RepositoryModule<u8>], exports = [Repository<u8>])]
struct RepositoriesModule;

/// GL6, GL11: a generic module injects the repository, and its cycle check counts that.
#[tokio::test]
async fn generic_modules() {
    /// Takes the provider through its field.
    #[module()]
    struct UserModule<T: Send + Sync + 'static> {
        repository: Arc<Repository<u8>>,
    }

    /// Gives the argument.
    #[module(imports = [UserModule<u16>])]
    struct AppModule {
        repository: Arc<Repository<u8>>,
    }

    #[module]
    impl<T: Send + Sync + 'static> UserModule<T> {
        /// Reads the field.
        async fn on_module_init() -> Result<()> {
            let Repository(PhantomData) = &*self.repository;
            note("generic")
        }
    }

    #[module]
    impl AppModule {
        /// Reads the field.
        async fn on_module_init() -> Result<()> {
            let Repository(PhantomData) = &*self.repository;
            note("root")
        }
    }
    let _service = common::service::<AppModule>().await;
    assert_eq!(JOURNAL.take(), ["generic", "root"]);
}

/// GL14: a test of one feature replaces the global provider, and finds it without an export.
#[tokio::test]
async fn overridden_provider() {
    let module = Test::create_testing_module::<CatsModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database { name: "main" }))
        .compile()
        .await
        .unwrap();
    assert_eq!(CREATED.take(), 0);
    let database = module.get::<Database>().unwrap();
    assert!(Arc::ptr_eq(
        &database,
        &module.get::<Service>().unwrap().database
    ));
}

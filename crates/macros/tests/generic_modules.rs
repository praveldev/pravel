//! `#[module]` on structs with type parameters, compiled and run.

#![deny(warnings)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

mod common;

use std::{cell::RefCell, marker::PhantomData};

use common::{get, service};
use pravel::{ModuleOptions, OptionsModule, prelude::*};
use pravel_testing::Test;

/// Settings of a database.
pub struct DbConfig {
    url: String,
}

/// The database configured by `O`.
pub struct Database<O> {
    url: String,
    marker: PhantomData<fn() -> O>,
}

#[injectable]
impl<O: ModuleOptions<Options = DbConfig>> Database<O> {
    /// Creates the provider from the options.
    fn new(config: Arc<DbConfig>) -> Self {
        Self {
            url: config.url.clone(),
            marker: PhantomData,
        }
    }
}

/// Module configured by `O`, without fields of its own.
#[module(imports = [OptionsModule<O>], providers = [Database<O>], exports = [Database<O>])]
pub struct DbModule<O: ModuleOptions<Options = DbConfig>>;

/// Provides [`Config`].
#[module(providers = [{ provide: Config, use_value: Config("reporting") }], exports = [Config])]
pub struct ConfigModule;

/// Configuration of the application.
pub struct Config(&'static str);

/// Fixed options (`forRoot`).
pub struct MainDb;

impl ModuleOptions for MainDb {
    type Options = DbConfig;
    type Imports = ();

    /// Returns a fixed URL.
    async fn create((): ()) -> Result<DbConfig> {
        Ok(DbConfig { url: "main".into() })
    }
}

/// Options that come from another module (`forRootAsync`).
pub struct ReportingDb;

impl ModuleOptions for ReportingDb {
    type Options = DbConfig;
    type Imports = (Arc<ConfigModule>,);

    /// Reads the URL from [`Config`].
    async fn create((config,): Self::Imports) -> Result<DbConfig> {
        let url = config.get::<Config>().0.into();
        Ok(DbConfig { url })
    }
}

/// Reads both databases.
#[injectable]
pub struct Reports {
    main: Arc<Database<MainDb>>,
    reporting: Arc<Database<ReportingDb>>,
}

/// Imports both instances, and one of them again through another module.
#[module(
    imports = [DbModule<MainDb>, DbModule<ReportingDb>, UsersModule],
    providers = [Reports],
    exports = [Reports, Users],
)]
pub struct AppModule;

/// Reads the main database.
#[injectable]
pub struct Users {
    main: Arc<Database<MainDb>>,
}

/// Imports the main database.
#[module(imports = [DbModule<MainDb>], providers = [Users], exports = [Users])]
pub struct UsersModule;

/// DM1-a, DM1-b, DM1-c, DM2-a, DM2-b: each marker has its own database, and a marker has one, wherever it is imported.
#[tokio::test]
async fn instances_of_a_configured_module() {
    let app = Factory::create_application_context::<AppModule>()
        .await
        .unwrap();
    let reports = app.get::<Reports>();
    assert_eq!(reports.main.url, "main");
    assert_eq!(reports.reporting.url, "reporting");
    assert!(Arc::ptr_eq(&reports.main, &app.get::<Users>().main));
}

/// DM4: an override replaces the provider of one instance.
#[tokio::test]
async fn override_in_one_instance() {
    let replacement = Arc::new(Database::<MainDb> {
        url: "fake".into(),
        marker: PhantomData,
    });
    let app = Test::create_testing_module::<AppModule>()
        .override_provider::<Database<MainDb>>()
        .use_value(replacement)
        .compile()
        .await
        .unwrap();
    let reports = app.get::<Reports>().unwrap();
    assert_eq!(reports.main.url, "fake");
    assert_eq!(reports.reporting.url, "reporting");
}

/// Something that has a name.
pub trait Named: Send + Sync + 'static {
    /// The name.
    const NAME: &'static str;
}

impl Named for u8 {
    const NAME: &'static str = "u8";
}

impl Named for u16 {
    const NAME: &'static str = "u16";
}

// Hooks in the order they ran. Each test runs on its own thread, so it sees only its own.
thread_local! {
    static EVENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Class whose fields are injected, except the marker. Its hook has the bounds of the module.
#[injectable]
pub struct Deep<T: Named> {
    marker: PhantomData<fn() -> T>,
    label: Arc<Label<T>>,
}

/// Value made from the parameter.
pub struct Label<T>(&'static str, PhantomData<fn() -> T>);

/// Class behind a trait, with a hook too.
#[injectable]
pub struct Plain<T: 'static>(std::marker::PhantomData<fn() -> T>);

/// Trait that hides a class or a value.
pub trait Hidden<T>: Send + Sync {}

impl<T: 'static> Hidden<T> for Plain<T> {}

/// Class with a hook for one type only.
#[injectable]
pub struct Narrow<T: 'static>(PhantomData<fn() -> T>);

impl<T: Named> OnModuleInit for Deep<T> {
    /// Records the label.
    async fn on_module_init(&self) -> Result<()> {
        let _ = self.marker;
        EVENTS.with_borrow_mut(|events| events.push(format!("deep {}", self.label.0)));
        Ok(())
    }
}

impl<T: Named> OnApplicationShutdown for Deep<T> {
    /// Records the label.
    async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
        EVENTS.with_borrow_mut(|events| events.push(format!("shutdown {}", self.label.0)));
        Ok(())
    }
}

impl<T: Named> OnModuleInit for Plain<T> {
    /// Records the name.
    async fn on_module_init(&self) -> Result<()> {
        EVENTS.with_borrow_mut(|events| events.push(format!("plain {}", T::NAME)));
        Ok(())
    }
}

impl OnModuleInit for Narrow<u8> {
    /// Records the call, which never comes.
    async fn on_module_init(&self) -> Result<()> {
        EVENTS.with_borrow_mut(|events| events.push("narrow".into()));
        Ok(())
    }
}

/// Answers with the label.
#[injectable]
pub struct LabelController<T: Named> {
    deep: Arc<Deep<T>>,
}

#[controller("label")]
impl<T: Named> LabelController<T> {
    /// Returns the label.
    #[get]
    fn index(&self) -> &'static str {
        self.deep.label.0
    }
}

/// Module with every kind of provider, two parameters, one of them unsized, a condition and a field.
#[module(
    controllers = [LabelController<T>],
    providers = [
        Deep<T>,
        { provide: Label<T>, use_factory: || async { Ok(Label::<T>(T::NAME, PhantomData)) } },
        { provide: dyn Hidden<T>, use_class: Plain<T> },
        { provide: Box<dyn Hidden<T>>, use_value: Box::new(Plain::<T>(PhantomData)) },
        { provide: Arc<Deep<T>>, use_factory: |deep: Arc<Deep<T>>| async { Ok(Arc::new(deep)) }, inject: [Deep<T>] },
        Narrow<T>,
    ],
    exports = [Deep<T>, dyn Hidden<T>],
)]
pub struct EverythingModule<T: Named, U: ?Sized = dyn Send>
where
    U: 'static,
{
    /// Injected like in any module.
    pub deep: Arc<Deep<T>>,
}

/// Generic module that only imports another one.
#[module(imports = [EverythingModule<T, str>])]
pub struct ImportsOnlyModule<T: Named>;

/// Imports the generic modules.
#[module(imports = [ImportsOnlyModule<u8>, EverythingModule<u16>])]
pub struct EverythingRoot;

/// DM3-a, DM6-b: the hooks run once per instance, dependencies first. One with a narrower bound than the module's is
/// skipped.
#[tokio::test]
async fn hooks_of_generic_modules() {
    let mut app = Factory::create_application_context::<EverythingRoot>()
        .await
        .unwrap();
    let events = EVENTS.take();
    assert_eq!(events, ["plain u8", "deep u8", "plain u16", "deep u16"]);
    app.close().await.unwrap();
    let events = EVENTS.take();
    assert_eq!(events, ["shutdown u16", "shutdown u8"]);
}

/// Imports a module with a controller.
#[module(imports = [EverythingModule<u16>])]
pub struct ControllerRoot;

/// DM5-a: a controller of a generic module answers, and the fields of the module are injected.
#[tokio::test]
async fn controller_of_a_generic_module() {
    let http = service::<ControllerRoot>().await;
    assert_eq!(
        get(&http, "/label").await,
        (StatusCode::OK, "u16".to_owned())
    );
    let module = EverythingModule::<u16>::create(()).await.unwrap();
    assert!(Arc::ptr_eq(&module.deep, &module.get::<Deep<u16>>()));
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

/// Imports the module with broken options.
#[module(imports = [DbModule<BrokenDb>])]
pub struct BrokenRoot;

/// DM1-d: when the options fail, the error names their module with its marker.
#[tokio::test]
async fn failing_options() {
    let result = Factory::create_application_context::<BrokenRoot>().await;
    let Err(AppError::Module { module, .. }) = result else {
        panic!("the options did not fail");
    };
    assert_eq!(module, "OptionsModule<BrokenDb>");
}

/// Provider that cannot be created.
pub struct Refusing<T>(PhantomData<fn() -> T>);

#[injectable]
impl<T: Named> Refusing<T> {
    /// Always fails.
    fn new() -> Result<Self> {
        Err(BadRequestException::new(T::NAME).into())
    }
}

/// Module whose provider fails.
#[module(providers = [Refusing<T>])]
pub struct RefusingModule<T: Named>;

/// DM3-b: the error of a generic module names its arguments.
#[tokio::test]
async fn failing_generic_module() {
    let result = Factory::create_application_context::<RefusingModule<u16>>().await;
    let Err(AppError::Module { module, .. }) = result else {
        panic!("the module did not fail");
    };
    assert_eq!(module, "RefusingModule<u16>");
}

/// DM5-b: two instances of a module with a controller declare the same route twice.
#[tokio::test]
async fn controller_in_two_instances() {
    let mut app = Factory::create::<EverythingRoot>().await.unwrap();
    let result = app.init().await;
    assert!(matches!(result, Err(AppError::DuplicateRoute { .. })));
}

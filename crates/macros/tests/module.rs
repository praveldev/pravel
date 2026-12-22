//! `#[module]` and `#[injectable]`: every kind of provider, import, export and hook.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    cell::Cell,
    sync::{Arc, Mutex},
};

use common::{get, service};
use pravel::prelude::*;

/// Gives the time.
pub trait Clock: Send + Sync {
    /// Returns the time.
    fn now(&self) -> u64;
}

/// Clock that always gives the same time.
pub struct FixedClock(u64);

#[injectable]
impl FixedClock {
    /// Creates the clock. Never fails; async and fallible to test that form.
    async fn new() -> Result<Self, std::io::Error> {
        Ok(Self(7))
    }
}

impl Clock for FixedClock {
    /// Returns the fixed time.
    fn now(&self) -> u64 {
        self.0
    }
}

/// Setting read by the factory.
pub struct Config {
    url: String,
}

/// Reads a setting. Fails when `url` is empty.
fn read_url(url: &str) -> Result<String> {
    if url.is_empty() {
        return Err(Exception::from(BadRequestException::new("no url")));
    }
    Ok(url.to_owned())
}

/// Connection made by a factory.
pub struct Pool {
    url: String,
}

thread_local! {
    /// Counts the calls of [`connect`] in one test.
    static CONNECTIONS: Cell<usize> = const { Cell::new(0) };
}

/// Creates the pool. Never fails.
async fn connect(config: Arc<Config>) -> Result<Pool> {
    CONNECTIONS.set(CONNECTIONS.get() + 1);
    Ok(Pool {
        url: config.url.clone(),
    })
}

/// Generic provider.
pub struct Repository<T> {
    pool: Arc<Pool>,
    rows: Vec<T>,
}

#[injectable]
impl<T: Send + Sync + 'static> Repository<T> {
    /// Creates an empty repository.
    pub fn new(pool: Arc<Pool>) -> Self {
        let rows = Vec::new();
        Self { pool, rows }
    }
}

/// Uses every kind of provider.
pub struct Service {
    clock: Arc<dyn Clock>,
    boxed: Arc<dyn Fn() -> u64 + Send + Sync>,
    numbers: Arc<Repository<u8>>,
    names: Arc<Repository<String>>,
}

#[injectable]
impl Service {
    /// Creates the service.
    fn new(
        _reflector: Reflector,
        clock: Arc<dyn Clock>,
        boxed: Arc<dyn Fn() -> u64 + Send + Sync>,
        numbers: Arc<Repository<u8>>,
        names: Arc<Repository<String>>,
    ) -> Service {
        Self {
            clock,
            boxed,
            numbers,
            names,
        }
    }
}

/// Exports the pool under its own type and the clock under two.
#[module(
    providers = [
        { provide: dyn Clock, use_existing: FixedClock },
        FixedClock,
        { provide: Pool, use_factory: connect, inject: [Config] },
        { provide: Config, use_value: Config { url: read_url("db")? } },
    ],
    exports = [Pool, dyn Clock, FixedClock],
)]
pub struct InfraModule;

/// Listed out of order on purpose: the compiler finds the order.
#[module(
    imports = [InfraModule],
    providers = [
        Service,
        Repository<u8>,
        Repository<String>,
        {
            provide: dyn Fn() -> u64 + Send + Sync,
            use_factory: |clock: Arc<dyn Clock>| async move {
                let time = clock.now();
                Ok(Box::new(move || time + 1) as Box<dyn Fn() -> u64 + Send + Sync>)
            },
            inject: [dyn Clock],
        },
    ],
    exports = [Service, Pool],
)]
pub struct RootModule {
    /// Injected like a constructor parameter.
    pub service: Arc<Service>,
    reflector: Reflector,
}

/// All forms of providers reach their consumers, and each exists once.
#[tokio::test]
async fn providers_are_shared() {
    let app = Factory::create::<RootModule>().await.unwrap();
    let service = app.get::<Service>();
    assert_eq!((service.boxed)(), 8);
    let pool = app.get::<Pool>();
    assert_eq!(pool.url, "db");
    assert!(Arc::ptr_eq(&pool, &service.numbers.pool));
    assert!(Arc::ptr_eq(&pool, &service.names.pool));
    assert!(service.numbers.rows.is_empty() && service.names.rows.is_empty());
    assert_eq!(service.clock.now(), 7);
    assert_eq!(CONNECTIONS.get(), 1);
}

/// `use_existing` gives the same instance as its target, and fields of the module are injected.
#[tokio::test]
async fn aliases_and_module_fields() {
    let infra = Factory::create_application_context::<InfraModule>()
        .await
        .unwrap();
    let clock: Arc<dyn Clock> = infra.get::<FixedClock>();
    assert!(Arc::ptr_eq(&clock, &infra.get::<dyn Clock>()));

    let root = RootModule::create((Arc::new(InfraModule::create(()).await.unwrap()),))
        .await
        .unwrap();
    assert!(Arc::ptr_eq(
        &root.service,
        &Export::<Service>::export(&root)
    ));
    let _: Reflector = root.reflector;
}

/// The `?` of a value fails the creation of the module.
#[tokio::test]
async fn failing_value() {
    /// Has a value that cannot be created.
    #[module(providers = [{ provide: Config, use_value: Config { url: read_url("")? } }])]
    struct FailingModule;

    let result = Factory::create_application_context::<FailingModule>().await;
    assert!(matches!(result, Err(AppError::Module { .. })));
}

/// Hooks and guards in the order they ran.
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Records an event.
fn record(event: impl Into<String>) {
    EVENTS.lock().unwrap().push(event.into());
}

/// Returns the events since the last call.
fn take_events() -> Vec<String> {
    std::mem::take(&mut *EVENTS.lock().unwrap())
}

/// Implements two hooks that record their type.
macro_rules! record_hooks {
    ($($ty:ty: $name:literal),+) => {$(
        impl OnModuleInit for $ty {
            /// Records the call.
            async fn on_module_init(&self) -> Result<()> {
                record(concat!("init ", $name));
                Ok(())
            }
        }
        impl OnModuleDestroy for $ty {
            /// Records the call.
            async fn on_module_destroy(&self) -> Result<()> {
                record(concat!("destroy ", $name));
                Ok(())
            }
        }
    )+};
}

/// Lowest provider.
#[injectable]
struct Low;

/// Provider that needs [`Low`].
struct High {
    _low: Arc<Low>,
}

#[injectable]
impl High {
    /// Creates the provider.
    fn new(low: Arc<Low>) -> Self {
        Self { _low: low }
    }
}

/// Provider made from an expression.
struct Setting;

/// Guard that records its calls.
struct Recorder(&'static str);

/// Guard created by the module.
struct OwnGuard;

#[injectable]
impl OwnGuard {
    /// Creates the guard, to show that global components have dependencies.
    fn new(_high: Arc<High>) -> Self {
        Self
    }
}

impl CanActivate for Recorder {
    /// Records the call and allows it.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        record(format!("guard {}", self.0));
        Ok(true)
    }
}

impl CanActivate for OwnGuard {
    /// Records the call and allows it.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        record("guard own");
        Ok(true)
    }
}

/// Guard on a route.
#[injectable]
struct RouteGuard;

impl CanActivate for RouteGuard {
    /// Records the call and allows it.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        record("guard route");
        Ok(true)
    }
}

/// Controller with one route.
#[injectable]
struct HooksController;

#[controller]
#[use_guards(RouteGuard)]
impl HooksController {
    /// Answers with nothing.
    #[get]
    fn index(&self) {}
}

/// Controller that shares the guard of the first one.
#[injectable]
struct OtherController;

#[controller("other")]
#[use_guards(RouteGuard)]
impl OtherController {}

/// Module with hooks everywhere. `High` stands before `Low`, which it needs.
#[module(
    controllers = [HooksController, OtherController],
    providers = [
        { provide: APP_GUARD, use_class: OwnGuard },
        High,
        Low,
        { provide: Setting, use_value: Setting },
        { provide: Recorder, use_value: Recorder("existing") },
        { provide: APP_GUARD, use_existing: Recorder },
        { provide: APP_GUARD, use_value: Recorder("value") },
    ],
)]
struct HooksModule;

record_hooks!(
    Low: "low", High: "high", Setting: "setting", OwnGuard: "own guard", RouteGuard: "route guard",
    HooksController: "controller", HooksModule: "module"
);

/// Hooks run once each, dependencies first, and global guards run in the order of `providers`.
#[tokio::test]
async fn hooks_and_global_components() {
    let mut app = Factory::create::<HooksModule>().await.unwrap();
    app.init().await.unwrap();
    let init = [
        "init setting",
        "init low",
        "init high",
        "init own guard",
        "init controller",
        "init route guard",
        "init module",
    ];
    assert_eq!(take_events(), init);

    let http = app.get_http_service().unwrap();
    assert_eq!(get(&http, "/").await.0, StatusCode::OK);
    let guards = ["guard own", "guard existing", "guard value", "guard route"];
    assert_eq!(take_events(), guards);

    app.close().await.unwrap();
    let destroy = [
        "destroy route guard",
        "destroy controller",
        "destroy own guard",
        "destroy high",
        "destroy low",
        "destroy setting",
        "destroy module",
    ];
    assert_eq!(take_events(), destroy);
}

/// Provider types whose names collide with generated variables or with each other.
mod awkward_names {
    use super::*;

    /// Same name as a generated variable.
    #[injectable]
    pub struct Scope;

    /// Same name as a generated variable.
    #[injectable]
    pub struct Enhancers;

    /// Its snake case name is a keyword.
    #[injectable]
    pub struct Type;

    /// Same name as an item of `pravel::__private`.
    #[injectable]
    pub struct HookProbe;

    /// Holds a second `Type`.
    pub mod nested {
        use pravel::prelude::*;

        /// Same name as another provider.
        #[injectable]
        pub struct Type;
    }

    /// Answers with a fixed text.
    #[injectable]
    pub struct Module;

    #[controller("names")]
    impl Module {
        /// A route whose name `Arc` also has.
        #[get]
        fn clone(&self) -> &'static str {
            "clone"
        }
    }

    /// Lists them all.
    #[module(
        providers = [Scope, Enhancers, Type, nested::Type, HookProbe],
        controllers = [Module],
        exports = [Type, nested::Type],
    )]
    pub struct AwkwardModule;
}

/// Generated names do not clash with the user's.
#[tokio::test]
async fn names_do_not_clash() {
    let http = service::<awkward_names::AwkwardModule>().await;
    assert_eq!(
        get(&http, "/names").await,
        (StatusCode::OK, "clone".to_owned())
    );
}

//! Overriding providers and enhancers of a testing module: rules OV1 to OV8 and OE1 to OE5 of 0.4.
//!
//! NestJS sources (nestjs/nest, version 12.7.4, the published packages): `@nestjs/testing/testing-module.builder.js`,
//! `@nestjs/core/injector/container.js` (`replace`) and `@nestjs/core/scanner.js` (`insertInjectable`). What NestJS does
//! was run on 2026-12-22 with `@nestjs/testing` 12.7.4:
//! - a provider is replaced in every module that has its token, and `useFactory` runs once for each of them;
//! - the dependencies of a replaced provider that are providers themselves are still created;
//! - an alias (`useExisting`) can be replaced, also when nobody uses it, and replacing its target changes the alias;
//! - an override that hits nothing is ignored (pravel fails `compile`, rule OV7);
//! - the hooks of the replacement run (pravel: behind a `dyn` token none run, rule OV8);
//! - `overrideGuard` does not reach `new RateLimit(5)` nor `APP_GUARD` with `useClass` (pravel does, rule OE1);
//! - the replaced guard keeps its place among the guards of its level, and a guard added with `useGlobalGuards`
//!   after `compile` is not replaced;
//! - the original guard is not constructed (pravel constructs it, rule OE3), and the hooks of the replacement run
//!   (pravel: none, rule OE4).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use pravel::{Handler, ModuleBuilder, ProviderCell, prelude::*};
use pravel_parity::*;
use pravel_testing::{Test, TestingModuleBuilder, request};

/// Empties the journal and returns the events recorded so far.
fn events() -> Vec<String> {
    take_journal()
}

/// The text of the error that `compile` gave, which must be `AppError::Testing`.
fn testing_error<T>(result: Result<T, AppError>) -> String {
    match result {
        Err(AppError::Testing(message)) => message,
        Err(other) => panic!("expected AppError::Testing, got {other:?}"),
        Ok(_) => panic!("expected AppError::Testing, got a module"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Providers
// ---------------------------------------------------------------------------------------------------------------

/// A provider that records its construction. The fake has another name.
struct Db {
    name: &'static str,
}

#[injectable]
impl Db {
    /// Records the construction and creates the real database.
    fn new() -> Self {
        record("new Db");
        Self { name: "real" }
    }
}

impl Db {
    /// Creates a replacement that records nothing.
    fn fake(name: &'static str) -> Self {
        Self { name }
    }
}

/// Defines a class that takes the `Db` of its module.
macro_rules! consumer {
    ($name:ident) => {
        /// A provider that holds the `Db` of its module.
        struct $name {
            db: Arc<Db>,
        }

        #[injectable]
        impl $name {
            /// Creates the consumer.
            fn new(db: Arc<Db>) -> Self {
                Self { db }
            }
        }
    };
}

consumer!(ConsumerA);
consumer!(ConsumerB);

/// Has its own `Db` and a consumer of it.
#[module(providers = [Db, ConsumerA])]
struct ModA;

/// Has its own `Db` and a consumer of it.
#[module(providers = [Db, ConsumerB])]
struct ModB;

/// Imports two modules that declare the same token.
#[module(imports = [ModA, ModB])]
struct Twins;

/// OV1-b: the same token in two modules is replaced in both, and neither real provider is built. Before the override
/// the two modules have two instances.
#[tokio::test]
async fn ov1_b_the_same_token_in_two_modules() {
    start_journal();
    let real = Test::create_testing_module::<Twins>().compile().await;
    let real = real.unwrap();
    assert!(testing_error(real.get::<Db>()).contains("two modules"));
    assert_eq!(events(), ["new Db", "new Db"]);

    let fake = Arc::new(Db::fake("fake"));
    let module = Test::create_testing_module::<Twins>()
        .override_provider::<Db>()
        .use_value(fake.clone())
        .compile()
        .await
        .unwrap();
    assert_eq!(events(), [] as [&str; 0], "no real constructor ran");
    let (a, b) = (
        module.get::<ConsumerA>().unwrap(),
        module.get::<ConsumerB>().unwrap(),
    );
    assert!(Arc::ptr_eq(&a.db, &fake) && Arc::ptr_eq(&b.db, &fake));
    assert!(Arc::ptr_eq(&module.get::<Db>().unwrap(), &fake));
    assert_eq!(fake.name, "fake");
}

/// OV3-a: `use_value` gives the same instance to both modules, so `get` finds it.
#[tokio::test]
async fn ov3_a_a_value_is_one_instance() {
    start_journal();
    let fake = Arc::new(Db::fake("one"));
    let module = Test::create_testing_module::<Twins>()
        .override_provider::<Db>()
        .use_value(fake.clone())
        .compile()
        .await
        .unwrap();
    let a = module.get::<ConsumerA>().unwrap();
    let b = module.get::<ConsumerB>().unwrap();
    assert!(Arc::ptr_eq(&a.db, &b.db));
    assert!(Arc::ptr_eq(&module.get::<Db>().unwrap(), &fake));
}

/// OV3-a: `use_factory` runs once for each module that declares the token, so the modules have two instances and
/// `get` cannot choose. NestJS does the same (run on 12.7.4: two calls).
#[tokio::test]
async fn ov3_a_a_factory_runs_for_each_module() {
    start_journal();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let module = Test::create_testing_module::<Twins>()
        .override_provider::<Db>()
        .use_factory(move || {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::new(Db::fake("made")))
            }
        })
        .compile()
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let a = module.get::<ConsumerA>().unwrap();
    let b = module.get::<ConsumerB>().unwrap();
    assert!(!Arc::ptr_eq(&a.db, &b.db));
    assert!(testing_error(module.get::<Db>()).contains("two modules"));
    assert_eq!(events(), [] as [&str; 0]);
}

/// Result of a factory that needs another provider.
struct Pool(u8);

/// Settings, a provider of its own.
struct Setting(u8);

/// A value that the expression of `use_value` reads.
struct Token(u8);

/// Records the call and creates a pool. Never fails.
async fn connect(setting: Arc<Setting>) -> Result<Pool> {
    record("connect");
    Ok(Pool(setting.0))
}

/// Records the call and parses the text, which fails for anything but a number.
async fn read_token(text: &str) -> std::result::Result<u8, std::num::ParseIntError> {
    record("read token");
    tokio::task::yield_now().await;
    text.parse()
}

/// A factory with an `inject` list and a value whose expression fails with `?`.
#[module(providers = [
    { provide: Setting, use_value: Setting(1) },
    { provide: Pool, use_factory: connect, inject: [Setting] },
    { provide: Token, use_value: Token(read_token("not a number").await?) },
])]
struct RecipeModule;

/// OV2-b: a factory with `inject` and a `use_value` that fails with `?` do not run when replaced. Without the
/// overrides the second one fails the module.
#[tokio::test]
async fn ov2_b_replaced_recipes_do_not_run() {
    start_journal();
    let failure = Test::create_testing_module::<RecipeModule>()
        .compile()
        .await;
    assert!(matches!(failure, Err(AppError::Module { .. })), "control");
    assert_eq!(events(), ["read token"]);

    let module = Test::create_testing_module::<RecipeModule>()
        .override_provider::<Pool>()
        .use_value(Arc::new(Pool(8)))
        .override_provider::<Token>()
        .use_value(Arc::new(Token(9)))
        .compile()
        .await
        .unwrap();
    assert_eq!(events(), [] as [&str; 0], "neither recipe ran");
    assert_eq!(module.get::<Pool>().unwrap().0, 8);
    assert_eq!(module.get::<Token>().unwrap().0, 9);
}

/// A provider that a replaced one needs, and that does work when it is created.
struct Pond;

#[injectable]
impl Pond {
    /// Records the construction.
    fn new() -> Self {
        record("new Pond");
        Self
    }
}

/// A provider that needs the pond.
struct Database {
    pond: Arc<Pond>,
}

#[injectable]
impl Database {
    /// Records the construction.
    fn new(pond: Arc<Pond>) -> Self {
        record("new Database");
        Self { pond }
    }
}

/// Lists the provider and its dependency.
#[module(providers = [Database, Pond])]
struct DataModule;

/// OV2-c: the dependency of a replaced provider is still created, because it is listed itself (NestJS does the same,
/// run on 12.7.4). With both replaced, it is not created.
#[tokio::test]
async fn ov2_c_the_dependency_of_a_replaced_provider() {
    start_journal();
    Test::create_testing_module::<DataModule>()
        .compile()
        .await
        .unwrap();
    assert_eq!(events(), ["new Pond", "new Database"]);

    let module = Test::create_testing_module::<DataModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database {
            pond: Arc::new(Pond),
        }))
        .compile()
        .await
        .unwrap();
    assert_eq!(events(), ["new Pond"], "the pond is created once");
    assert!(!Arc::ptr_eq(
        &module.get::<Pond>().unwrap(),
        &module.get::<Database>().unwrap().pond
    ));

    Test::create_testing_module::<DataModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(Database {
            pond: Arc::new(Pond),
        }))
        .override_provider::<Pond>()
        .use_value(Arc::new(Pond))
        .compile()
        .await
        .unwrap();
    assert_eq!(events(), [] as [&str; 0], "nothing is created");
}

/// Gives the time.
trait Clock: Send + Sync {
    /// Returns the time.
    fn now(&self) -> u64;
}

/// A second view of the same class, for an alias that nobody uses.
trait Time: Send + Sync {
    /// Returns the time.
    fn ticks(&self) -> u64;
}

/// The real clock. Its `id` tells it from a replacement.
struct SystemClock {
    id: u64,
}

#[injectable]
impl SystemClock {
    /// Records the construction.
    fn new() -> Self {
        record("new SystemClock");
        Self { id: 1 }
    }
}

impl Clock for SystemClock {
    /// Returns the id.
    fn now(&self) -> u64 {
        self.id
    }
}

impl Time for SystemClock {
    /// Returns the id.
    fn ticks(&self) -> u64 {
        self.id
    }
}

/// Another type behind the token `dyn Clock`.
struct FakeClock(u64);

impl Clock for FakeClock {
    /// Returns the fixed time.
    fn now(&self) -> u64 {
        self.0
    }
}

impl Time for FakeClock {
    /// Returns the fixed time.
    fn ticks(&self) -> u64 {
        self.0
    }
}

/// Uses the clock through the alias.
struct ByAlias {
    clock: Arc<dyn Clock>,
}

#[injectable]
impl ByAlias {
    /// Creates the consumer.
    fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock }
    }
}

/// Uses the clock by its class.
struct ByTarget {
    clock: Arc<SystemClock>,
}

#[injectable]
impl ByTarget {
    /// Creates the consumer.
    fn new(clock: Arc<SystemClock>) -> Self {
        Self { clock }
    }
}

/// Two aliases of one class. Only one of them has a user.
#[module(providers = [
    ByAlias,
    ByTarget,
    SystemClock,
    { provide: dyn Clock, use_existing: SystemClock },
    { provide: dyn Time, use_existing: SystemClock },
])]
struct AliasModule;

/// OV4-a: replacing the alias changes what its users get and leaves the target alone.
#[tokio::test]
async fn ov4_a_a_replaced_alias() {
    start_journal();
    let module = Test::create_testing_module::<AliasModule>()
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(FakeClock(7)))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<ByAlias>().unwrap().clock.now(), 7);
    assert_eq!(module.get::<ByTarget>().unwrap().clock.now(), 1);
    assert_eq!(events(), ["new SystemClock"], "the target is still created");
}

/// OV4-a: replacing the target changes what the alias gives, and the class is not built.
#[tokio::test]
async fn ov4_a_a_replaced_target() {
    start_journal();
    let module = Test::create_testing_module::<AliasModule>()
        .override_provider::<SystemClock>()
        .use_value(Arc::new(SystemClock { id: 9 }))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<ByAlias>().unwrap().clock.now(), 9);
    assert_eq!(module.get::<ByTarget>().unwrap().clock.now(), 9);
    assert_eq!(events(), [] as [&str; 0]);
}

/// OV4-a: an alias that nobody uses can be replaced, and `compile` succeeds. NestJS accepts it too.
#[tokio::test]
async fn ov4_a_an_alias_nobody_uses() {
    start_journal();
    let module = Test::create_testing_module::<AliasModule>()
        .override_provider::<dyn Time>()
        .use_value(Arc::new(FakeClock(5)))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<ByAlias>().unwrap().clock.now(), 1);
    assert_eq!(module.get::<dyn Time>().unwrap().ticks(), 5);
}

/// A module written by hand: one provider through a cell, one without.
struct HandModule {
    db: Arc<Db>,
    plain: Arc<Plain>,
}

/// Created without a cell, so a test cannot replace it.
struct Plain;

impl Module for HandModule {
    type Imports = ();

    /// Creates the database through a cell, and the plain provider directly.
    async fn create((): ()) -> Result<Self> {
        let db = ProviderCell::<Db>::new()
            .get_or_init(async {
                record("open Db");
                Ok(Arc::new(Db { name: "real" }))
            })
            .await?;
        record("new Plain");
        Ok(Self {
            db,
            plain: Arc::new(Plain),
        })
    }

    /// Declares nothing.
    fn configure(self: &Arc<Self>, _module: &mut ModuleBuilder) {}
}

/// OV4-b: a hand-written module that creates a provider through a `ProviderCell` can have it replaced, and one
/// that does not cannot: OV7 names it and gives the advice.
#[tokio::test]
async fn ov4_b_a_hand_written_module() {
    start_journal();
    let module = Test::create_testing_module::<HandModule>()
        .override_provider::<Db>()
        .use_value(Arc::new(Db::fake("fake")))
        .compile()
        .await
        .unwrap();
    assert_eq!(events(), ["new Plain"], "the cell did not run its recipe");
    assert_eq!(module.get::<Db>().unwrap().name, "fake");

    let message = testing_error(
        Test::create_testing_module::<HandModule>()
            .override_provider::<Plain>()
            .use_value(Arc::new(Plain))
            .compile()
            .await,
    );
    assert!(message.contains("override_provider"), "{message}");
    assert!(message.contains("Plain"), "{message}");
    assert!(message.contains("ProviderCell"), "{message}");
    let _ = (|module: Arc<HandModule>| (module.db.name, module.plain.clone()),);
}

/// A type that is both a provider and a guard.
struct Both {
    name: &'static str,
}

#[injectable]
impl Both {
    /// Records the construction.
    fn new() -> Self {
        record("new Both");
        Self { name: "real" }
    }
}

impl CanActivate for Both {
    /// Records the call and lets the request in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record("guard real");
        Ok(true)
    }
}

/// Guarded by the type that is also a provider.
#[injectable]
struct BothController;

#[controller("both")]
#[use_guards(Both)]
impl BothController {
    /// Records the call.
    #[get]
    fn ok(&self) -> Result<&'static str> {
        record("handler");
        Ok("ok")
    }
}

/// Lists the type as a provider and uses it as a guard.
#[module(controllers = [BothController], providers = [Both])]
struct BothModule;

/// Initializes the application of a builder, and returns it.
async fn started<M: Module>(builder: TestingModuleBuilder<M>) -> App<M, AxumAdapter> {
    let mut app = builder.compile().await.unwrap().create_application();
    app.init().await.unwrap();
    app
}

/// OV5-a: the override of the provider and that of the guard of one type apply side by side, because providers and
/// enhancers are kept apart (as in NestJS).
#[tokio::test]
async fn ov5_a_provider_and_guard_of_one_type() {
    start_journal();
    let module = Test::create_testing_module::<BothModule>()
        .override_provider::<Both>()
        .use_value(Arc::new(Both { name: "provider" }))
        .override_guard::<Both>()
        .use_value(guard(|_| {
            record("guard fake");
            Ok(true)
        }))
        .compile()
        .await
        .unwrap();
    assert_eq!(module.get::<Both>().unwrap().name, "provider");
    let mut app = module.create_application();
    app.init().await.unwrap();
    let response = request(&app).get("/both").send().await.unwrap();
    assert_eq!(response.text(), "ok");
    // The guard class is constructed for its place in the controller and then not used (OE3). The provider is not.
    assert_eq!(events(), ["new Both", "guard fake", "handler"]);
}

/// OV5-a: the second override of the guard type replaces the first.
#[tokio::test]
async fn ov5_a_the_second_guard_override_wins() {
    start_journal();
    let app = started(
        Test::create_testing_module::<BothModule>()
            .override_guard::<Both>()
            .use_value(guard(|_| {
                record("first");
                Ok(true)
            }))
            .override_guard::<Both>()
            .use_value(guard(|_| {
                record("second");
                Ok(true)
            })),
    )
    .await;
    request(&app).get("/both").send().await.unwrap();
    // Once for the provider, once for the guard that was replaced (OE3).
    assert_eq!(events(), ["new Both", "new Both", "second", "handler"]);
}

/// A concrete class whose hooks record the name of the instance.
struct Store {
    name: &'static str,
}

#[injectable]
impl Store {
    /// Records the construction.
    fn new() -> Self {
        record("new Store");
        Self { name: "real" }
    }
}

/// Implements the five hooks of `Store` so that they record `<name> <hook>`.
macro_rules! named_hooks {
    ($($hook:ident: $trait:ident),+) => {$(
        impl $trait for Store {
            /// Records the call.
            async fn $hook(&self) -> Result<()> {
                record(format!("{} {}", self.name, stringify!($hook)));
                Ok(())
            }
        }
    )+};
}

named_hooks!(on_module_init: OnModuleInit, on_application_bootstrap: OnApplicationBootstrap, on_module_destroy: OnModuleDestroy);

impl BeforeApplicationShutdown for Store {
    /// Records the call.
    async fn before_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
        record(format!("{} before_application_shutdown", self.name));
        Ok(())
    }
}

impl OnApplicationShutdown for Store {
    /// Records the call.
    async fn on_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
        record(format!("{} on_application_shutdown", self.name));
        Ok(())
    }
}

/// Uses the store of the module it imports.
struct Reader {
    _store: Arc<Store>,
}

#[injectable]
impl Reader {
    /// Creates the reader.
    fn new(store: Arc<Store>) -> Self {
        Self { _store: store }
    }
}

journal_hooks!(Reader => "reader");

/// Owns the store.
#[module(providers = [Store], exports = [Store])]
struct StoreModule;

/// Imports the store module.
#[module(imports = [StoreModule], providers = [Reader])]
struct ReaderModule;

/// OV8-a: the fake of a concrete type gets all five hooks, in the order of L1 and L2: the imported module first on
/// the way up and last on the way down. The real store is not built.
#[tokio::test]
async fn ov8_a_hooks_run_on_the_fake() {
    start_journal();
    let mut context = Test::create_testing_module::<ReaderModule>()
        .override_provider::<Store>()
        .use_value(Arc::new(Store { name: "fake" }))
        .compile()
        .await
        .unwrap()
        .create_application_context()
        .await
        .unwrap();
    context.close().await.unwrap();
    let expected = [
        "fake on_module_init",
        "reader on_module_init",
        "fake on_application_bootstrap",
        "reader on_application_bootstrap",
        "reader on_module_destroy",
        "fake on_module_destroy",
        "reader before_application_shutdown",
        "fake before_application_shutdown",
        "reader on_application_shutdown",
        "fake on_application_shutdown",
    ];
    assert_eq!(events(), expected);
}

/// The class behind `dyn Clock`, with all five hooks.
struct Hooked;

#[injectable]
impl Hooked {
    /// Records the construction.
    fn new() -> Self {
        record("new Hooked");
        Self
    }
}

impl Clock for Hooked {
    /// Returns the time.
    fn now(&self) -> u64 {
        1
    }
}

journal_hooks!(Hooked => "hooked");

/// A replacement with all five hooks, behind the same token.
struct HookedFake;

impl Clock for HookedFake {
    /// Returns the time.
    fn now(&self) -> u64 {
        2
    }
}

journal_hooks!(HookedFake => "fake");

/// Provides the class behind a trait.
#[module(providers = [{ provide: dyn Clock, use_class: Hooked }])]
struct BehindDynModule;

/// OV8-b: the class behind `dyn Clock` runs its hooks. Replaced, neither it nor its hooks run, and the hooks of the
/// replacement do not run either, because the token hides its type.
#[tokio::test]
async fn ov8_b_no_hook_behind_a_dyn_token() {
    start_journal();
    let mut context = Test::create_testing_module::<BehindDynModule>()
        .compile()
        .await
        .unwrap()
        .create_application_context()
        .await
        .unwrap();
    context.close().await.unwrap();
    let expected = [
        "new Hooked",
        "hooked on_module_init",
        "hooked on_application_bootstrap",
        "hooked on_module_destroy",
        "hooked before_application_shutdown",
        "hooked on_application_shutdown",
    ];
    assert_eq!(events(), expected);

    let mut context = Test::create_testing_module::<BehindDynModule>()
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(HookedFake))
        .compile()
        .await
        .unwrap()
        .create_application_context()
        .await
        .unwrap();
    context.close().await.unwrap();
    assert_eq!(events(), [] as [&str; 0]);
}

// ---------------------------------------------------------------------------------------------------------------
// Enhancers
// ---------------------------------------------------------------------------------------------------------------

/// Returns the events that start with one of `kinds`, in order.
fn only(events: &[String], kinds: &[&str]) -> Vec<String> {
    let wanted = |event: &&String| kinds.iter().any(|kind| event.starts_with(kind));
    events.iter().filter(wanted).cloned().collect()
}

/// Starts a controller at `/<path>` with hand-written routes.
fn controller(path: &str) -> ControllerBuilder<TestController> {
    ControllerBuilder::new(path)
}

/// A handler that records `handler` and answers `ok`.
fn ok_handler() -> impl Handler<TestController, ()> {
    |_: Arc<TestController>| async {
        record("handler");
        Ok::<_, Exception>("ok")
    }
}

/// Creates the testing module of the hand-written module that serves the routes `routes` builds, with the overrides
/// of `configure`, initializes the application and sends `GET path`.
///
/// `routes` runs while the module is configured, that is inside `compile`: a builder made earlier asked for its
/// enhancers before the test could replace them.
async fn by_hand(
    routes: impl FnOnce() -> ControllerBuilder<TestController> + Send + 'static,
    configure: impl FnOnce(TestingModuleBuilder<Node<'R'>>) -> TestingModuleBuilder<Node<'R'>>,
    path: &str,
) -> pravel_testing::TestResponse {
    start_journal();
    let mut routes = Some(routes);
    let setup = Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes());
        }
    });
    let work = async {
        let app = started(configure(Test::create_testing_module::<Node<'R'>>())).await;
        request(&app).get(path).send().await.unwrap()
    };
    create_with(setup, work).await
}

/// Initializes the application of `M` with the overrides of `builder`, sends `GET path` and returns the response.
async fn by_macro<M: Module>(
    builder: TestingModuleBuilder<M>,
    path: &str,
) -> pravel_testing::TestResponse {
    start_journal();
    let app = started(builder).await;
    request(&app).get(path).send().await.unwrap()
}

/// A guard that takes a number from its constructor, like `RateLimit.new(5)` in a decorator.
struct RateLimit {
    limit: u32,
}

impl RateLimit {
    /// Creates the guard.
    fn new(limit: u32) -> Self {
        Self { limit }
    }
}

impl CanActivate for RateLimit {
    /// Records the limit and lets the request in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("rate {}", self.limit));
        Ok(true)
    }
}

/// Guarded by an instance that the attribute builds.
#[injectable]
struct LimitedController;

#[controller("limited")]
#[use_guards(RateLimit::new(5))]
impl LimitedController {
    /// Records the call.
    #[get]
    fn ok(&self) -> Result<&'static str> {
        record("handler");
        Ok("ok")
    }
}

/// Serves the guarded controller.
#[module(controllers = [LimitedController])]
struct LimitedModule;

/// A guard that records `fake` and decides.
fn fake_guard(allow: bool) -> impl CanActivate {
    guard(move |_| {
        record("fake guard");
        Ok(allow)
    })
}

/// OE1-b: an instance given to an attribute is replaced. NestJS does not replace `new RateLimit(5)`; pravel does.
#[tokio::test]
async fn oe1_b_an_instance_in_an_attribute() {
    let response = by_macro(Test::create_testing_module::<LimitedModule>(), "/limited").await;
    assert_eq!(response.text(), "ok");
    assert_eq!(events(), ["rate 5", "handler"]);

    let builder = Test::create_testing_module::<LimitedModule>()
        .override_guard::<RateLimit>()
        .use_value(fake_guard(true));
    by_macro(builder, "/limited").await;
    assert_eq!(events(), ["fake guard", "handler"]);

    let builder = Test::create_testing_module::<LimitedModule>()
        .override_guard::<RateLimit>()
        .use_value(fake_guard(false));
    let response = by_macro(builder, "/limited").await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(events(), ["fake guard"], "the handler did not run");
}

/// OE1-b by hand: the same instance in `RouteBuilder::use_guards`.
#[tokio::test]
async fn oe1_b_an_instance_in_a_route_by_hand() {
    let routes = || {
        controller("limited").route(
            RouteBuilder::get("")
                .use_guards(RateLimit::new(5))
                .handler(ok_handler()),
        )
    };
    by_hand(routes, |builder| builder, "/limited").await;
    assert_eq!(events(), ["rate 5", "handler"]);
    let replaced = |builder: TestingModuleBuilder<Node<'R'>>| {
        builder
            .override_guard::<RateLimit>()
            .use_value(fake_guard(true))
    };
    by_hand(routes, replaced, "/limited").await;
    assert_eq!(events(), ["fake guard", "handler"]);
}

/// Three guards of one controller.
#[injectable]
struct ThreeGuards;

#[controller("three")]
#[use_guards(Step<'C', 1>, Step<'C', 2>, Step<'C', 3>)]
impl ThreeGuards {
    /// Records the call.
    #[get]
    fn ok(&self) -> Result<&'static str> {
        record("handler");
        Ok("ok")
    }
}

/// Serves the controller with three guards.
#[module(controllers = [ThreeGuards])]
struct ThreeModule;

/// A guard that records `fake`.
fn fake_in_order() -> impl CanActivate {
    guard(|_| {
        record("fake");
        Ok(true)
    })
}

/// OE1-c: the replaced guard keeps its place among the guards of its level (P1). NestJS does the same (run on
/// 12.7.4: `G2, G fake, G3`).
#[tokio::test]
async fn oe1_c_the_middle_guard_keeps_its_place() {
    let expected = ["guard C1", "fake", "guard C3", "handler"];
    let builder = Test::create_testing_module::<ThreeModule>()
        .override_guard::<Step<'C', 2>>()
        .use_value(fake_in_order());
    by_macro(builder, "/three").await;
    assert_eq!(events(), expected);

    let routes = || {
        controller("three")
            .use_guards(Step::<'C', 1>)
            .use_guards(Step::<'C', 2>)
            .use_guards(Step::<'C', 3>)
            .route(RouteBuilder::get("").handler(ok_handler()))
    };
    let replaced = |builder: TestingModuleBuilder<Node<'R'>>| {
        builder
            .override_guard::<Step<'C', 2>>()
            .use_value(fake_in_order())
    };
    by_hand(routes, replaced, "/three").await;
    assert_eq!(events(), expected);
}

/// An interceptor, a route-level pipe and a filter of one controller.
#[injectable]
struct WrappedController;

#[controller("wrapped")]
#[use_interceptors(Step<'C', 1>)]
#[use_pipes(Step<'C', 1>)]
#[use_filters(Step<'C', 1>)]
impl WrappedController {
    /// Records the call and returns the id.
    #[get("ok/:id")]
    fn ok(&self, #[param("id")] id: Value) -> Value {
        record("handler");
        id
    }

    /// Fails with a 404.
    #[get("fail")]
    fn fail(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// Serves the controller with three kinds of enhancer.
#[module(controllers = [WrappedController])]
struct WrappedModule;

/// A pipe that records `fake pipe`.
struct FakePipe;

impl PipeTransform for FakePipe {
    type Output = Value;

    /// Records the call and returns the value.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        record("fake pipe");
        Ok(value)
    }
}

/// Replaces the three enhancers of `Step<'C', 1>`. The filter catches another exception type than the original.
fn replace_wrapping<M: Module>(builder: TestingModuleBuilder<M>) -> TestingModuleBuilder<M> {
    builder
        .override_interceptor::<Step<'C', 1>>()
        .use_value(interceptor(|_, next| {
            Box::pin(async move {
                record("fake before");
                let reply = next.handle().await;
                record("fake after");
                reply
            })
        }))
        .override_pipe::<Step<'C', 1>>()
        .use_value(FakePipe)
        .override_filter::<Step<'C', 1>>()
        .use_value(filter(|_: &NotFoundException, _| {
            record("fake filter");
            Ok(Reply::data("fake filter"))
        }))
}

/// What a request to the wrapped controller recorded, for the original and for the replaced enhancers.
const WRAPPED_ORIGINAL: [&str; 4] = ["before C1", "pipe C1 Param(id)", "handler", "after C1"];

/// The same with the enhancers replaced.
const WRAPPED_REPLACED: [&str; 4] = ["fake before", "fake pipe", "handler", "fake after"];

/// OE1-d with macros: an interceptor, a route-level pipe and a filter are replaced, and each kind is replaced on its
/// own: `Step<'C', 1>` is all three, and one override touches one kind.
#[tokio::test]
async fn oe1_d_interceptor_pipe_and_filter_with_macros() {
    by_macro(
        Test::create_testing_module::<WrappedModule>(),
        "/wrapped/ok/1",
    )
    .await;
    assert_eq!(events(), WRAPPED_ORIGINAL);
    by_macro(
        Test::create_testing_module::<WrappedModule>(),
        "/wrapped/fail",
    )
    .await;
    assert_eq!(only(&events(), &["filter", "fake"]), ["filter C1"]);

    let response = by_macro(
        replace_wrapping(Test::create_testing_module::<WrappedModule>()),
        "/wrapped/ok/1",
    )
    .await;
    assert_eq!(response.text(), "1");
    assert_eq!(events(), WRAPPED_REPLACED);
    by_macro(
        replace_wrapping(Test::create_testing_module::<WrappedModule>()),
        "/wrapped/fail",
    )
    .await;
    assert_eq!(only(&events(), &["filter", "fake filter"]), ["fake filter"]);

    let only_interceptor = Test::create_testing_module::<WrappedModule>()
        .override_interceptor::<Step<'C', 1>>()
        .use_value(interceptor(|_, next| {
            Box::pin(async move {
                record("fake before");
                next.handle().await
            })
        }));
    by_macro(only_interceptor, "/wrapped/ok/1").await;
    assert_eq!(
        events(),
        ["fake before", "pipe C1 Param(id)", "handler"],
        "the pipe stayed"
    );
}

/// The same controller written with builder calls.
fn wrapped_by_hand() -> ControllerBuilder<TestController> {
    controller("wrapped")
        .use_interceptors(Step::<'C', 1>)
        .use_pipes(Step::<'C', 1>)
        .use_filters(Step::<'C', 1>)
        .route(RouteBuilder::get("ok/:id").params((param("id"),)).handler(
            |_: Arc<TestController>, id: Value| async move {
                record("handler");
                Ok::<_, Exception>(id)
            },
        ))
        .route(
            RouteBuilder::get("fail").handler(|_: Arc<TestController>| async {
                Err::<(), _>(NotFoundException::default())
            }),
        )
}

/// OE1-d by hand: the same results as with macros.
#[tokio::test]
async fn oe1_d_interceptor_pipe_and_filter_by_hand() {
    by_hand(wrapped_by_hand, |builder| builder, "/wrapped/ok/1").await;
    assert_eq!(events(), WRAPPED_ORIGINAL);
    by_hand(wrapped_by_hand, replace_wrapping, "/wrapped/ok/1").await;
    assert_eq!(events(), WRAPPED_REPLACED);
    by_hand(wrapped_by_hand, replace_wrapping, "/wrapped/fail").await;
    assert_eq!(only(&events(), &["filter", "fake filter"]), ["fake filter"]);
}

/// Name of the service of the message tests.
enum Echo {}

/// A message handler with a guard, and the same guard on a route.
#[injectable]
struct EchoController;

#[controller("echo")]
impl EchoController {
    /// Records the call and answers the number.
    #[message_pattern("echo")]
    #[use_guards(Step<'M', 1>)]
    async fn echo(&self, #[payload] number: i64) -> Result<i64> {
        record("handler");
        Ok(number)
    }
}

/// Serves the message handler.
#[module(controllers = [EchoController])]
struct EchoModule;

/// Sends `echo` to the service and returns the answer as text, `Ok(..)` or the error.
async fn ask(service: &pravel_testing::TestMicroservice) -> std::result::Result<i64, String> {
    let client = service.client::<Echo>();
    client
        .send::<i64>("echo", 3)
        .await
        .map_err(|error| format!("{error:?}"))
}

/// OE1-e: the guard of a message handler is replaced, and its refusal reaches the caller as `Forbidden resource`.
#[tokio::test]
async fn oe1_e_a_guard_on_a_message_handler() {
    start_journal();
    let service = Test::create_testing_module::<EchoModule>()
        .compile()
        .await
        .unwrap()
        .start_microservice()
        .await
        .unwrap();
    assert_eq!(ask(&service).await, Ok(3));
    assert_eq!(events(), ["guard M1", "handler"]);
    service.close().await.unwrap();

    let service = Test::create_testing_module::<EchoModule>()
        .override_guard::<Step<'M', 1>>()
        .use_value(fake_guard(false))
        .compile()
        .await
        .unwrap()
        .start_microservice()
        .await
        .unwrap();
    let error = ask(&service).await.unwrap_err();
    assert!(error.contains("Forbidden resource"), "{error}");
    assert_eq!(events(), ["fake guard"], "the handler did not run");
    service.close().await.unwrap();
}

/// OE1-e by hand: the same guard on a route of a hand-written controller.
#[tokio::test]
async fn oe1_e_a_guard_on_a_message_handler_by_hand() {
    start_journal();
    let mut routes = Some(|| {
        controller("echo").route(message_pattern("echo").use_guards(Step::<'M', 1>).handler(
            |_: Arc<TestController>| async {
                record("handler");
                Ok::<_, Exception>(3_i64)
            },
        ))
    });
    let setup = Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes());
        }
    });
    let work = async {
        let service = Test::create_testing_module::<Node<'R'>>()
            .override_guard::<Step<'M', 1>>()
            .use_value(fake_guard(false))
            .compile()
            .await
            .unwrap()
            .start_microservice()
            .await
            .unwrap();
        let error = ask(&service).await.unwrap_err();
        service.close().await.unwrap();
        error
    };
    let error = create_with(setup, work).await;
    assert!(error.contains("Forbidden resource"), "{error}");
    assert_eq!(events(), ["fake guard"]);
}

/// OE2-a: a guard that the test adds with `use_global_guards` after `compile` is not replaced, and it runs before
/// the guards of the controller. NestJS does the same (run on 12.7.4: `G real, G2, G fake, G3`).
#[tokio::test]
async fn oe2_a_a_global_guard_added_later_is_real() {
    start_journal();
    let mut app = Test::create_testing_module::<ThreeModule>()
        .override_guard::<Step<'C', 1>>()
        .use_value(fake_in_order())
        .compile()
        .await
        .unwrap()
        .create_application();
    app.use_global_guards(Step::<'C', 1>);
    app.init().await.unwrap();
    request(&app).get("/three").send().await.unwrap();
    assert_eq!(
        events(),
        ["guard C1", "fake", "guard C2", "guard C3", "handler"]
    );
}

/// A guard that needs a provider.
struct DepGuard {
    _dep: Arc<Dep>,
}

#[injectable]
impl DepGuard {
    /// Records the construction.
    fn new(dep: Arc<Dep>) -> Self {
        record("new DepGuard");
        Self { _dep: dep }
    }
}

impl CanActivate for DepGuard {
    /// Records the call and lets the request in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record("guard real");
        Ok(true)
    }
}

/// The provider of the guard.
struct Dep;

#[injectable]
impl Dep {
    /// Records the construction.
    fn new() -> Self {
        record("new Dep");
        Self
    }
}

/// Guarded by a class that has a dependency.
#[injectable]
struct DepController;

#[controller("dep")]
#[use_guards(DepGuard)]
impl DepController {
    /// Records the call.
    #[get]
    fn ok(&self) -> Result<&'static str> {
        record("handler");
        Ok("ok")
    }
}

/// Lists the controller and the dependency.
#[module(controllers = [DepController], providers = [Dep])]
struct DepModule;

/// OE3-a: the guard that was replaced is still constructed, once, and its dependency can be overridden. It is never
/// called. NestJS does not construct it (run on 12.7.4), which the specification lists as a difference.
#[tokio::test]
async fn oe3_a_the_replaced_guard_is_constructed_not_called() {
    start_journal();
    let builder = Test::create_testing_module::<DepModule>()
        .override_guard::<DepGuard>()
        .use_value(fake_guard(true))
        .override_provider::<Dep>()
        .use_value(Arc::new(Dep));
    let response = by_macro(builder, "/dep").await;
    assert_eq!(response.text(), "ok");
    assert_eq!(events(), ["new DepGuard", "fake guard", "handler"]);
}

/// A guard with hooks that record `<name> <hook>`.
struct HookedGuard;

#[injectable]
impl HookedGuard {
    /// Creates the guard.
    fn new() -> Self {
        Self
    }
}

impl CanActivate for HookedGuard {
    /// Lets the request in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record("guard real");
        Ok(true)
    }
}

journal_hooks!(HookedGuard => "real");

/// The replacement, with hooks of its own.
struct HookedFakeGuard;

impl CanActivate for HookedFakeGuard {
    /// Lets the request in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record("guard fake");
        Ok(true)
    }
}

journal_hooks!(HookedFakeGuard => "fake");

/// Guarded by a class with hooks.
#[injectable]
struct HookedController;

#[controller("hooked")]
#[use_guards(HookedGuard)]
impl HookedController {
    /// Records the call.
    #[get]
    fn ok(&self) -> Result<&'static str> {
        Ok("ok")
    }
}

/// Uses the guard as an enhancer only.
#[module(controllers = [HookedController])]
struct HookedModule;

/// Uses the guard as an enhancer and lists it as a provider.
#[module(controllers = [HookedController], providers = [HookedGuard])]
struct HookedProviderModule;

/// Runs the whole life of an application of `builder` and returns the events.
async fn lifetime<M: Module>(builder: TestingModuleBuilder<M>) -> Vec<String> {
    start_journal();
    let mut app = started(builder).await;
    app.close().await.unwrap();
    events()
}

/// OE4-a: the hooks of a guard run. Replaced, neither its hooks nor those of its replacement run. NestJS runs the
/// hooks of the replacement (run on 12.7.4: `init fake guard`), which the specification lists as a difference.
#[tokio::test]
async fn oe4_a_no_hook_of_a_replaced_guard() {
    let real = lifetime(Test::create_testing_module::<HookedModule>()).await;
    assert_eq!(only(&real, &["real"]).len(), 5, "control: {real:?}");

    let builder = Test::create_testing_module::<HookedModule>()
        .override_guard::<HookedGuard>()
        .use_value(HookedFakeGuard);
    assert_eq!(lifetime(builder).await, [] as [&str; 0]);
}

/// OE4-a: when the replaced class is also a provider, the hooks of the provider are skipped too, because the choice
/// is made by type. NestJS ran the hooks of that provider (run on 12.7.4: `init G`); the specification says to
/// override the provider instead.
#[tokio::test]
async fn oe4_a_the_provider_of_a_replaced_guard() {
    let real = lifetime(Test::create_testing_module::<HookedProviderModule>()).await;
    assert!(only(&real, &["real"]).len() >= 5, "control: {real:?}");

    let builder = Test::create_testing_module::<HookedProviderModule>()
        .override_guard::<HookedGuard>()
        .use_value(HookedFakeGuard);
    assert_eq!(lifetime(builder).await, [] as [&str; 0]);
}

/// A pipe that is used on one parameter only, and outputs a value.
struct OnlyOnParameter;

#[injectable]
impl OnlyOnParameter {
    /// Creates the pipe.
    fn new() -> Self {
        Self
    }
}

impl PipeTransform for OnlyOnParameter {
    type Output = Value;

    /// Records the call and returns the value.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        record("param pipe");
        Ok(value)
    }
}

/// A pipe used both on a route and on a parameter.
struct Both2;

#[injectable]
impl Both2 {
    /// Creates the pipe.
    fn new() -> Self {
        Self
    }
}

impl PipeTransform for Both2 {
    type Output = Value;

    /// Records the call and returns the value.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        record("real pipe");
        Ok(value)
    }
}

/// Has a pipe on a parameter, and a pipe on the route and the parameter.
#[injectable]
struct PipedController;

#[controller("piped")]
impl PipedController {
    /// Uses the pipe on its parameter only.
    #[get("only/:id")]
    fn only(&self, #[param("id", OnlyOnParameter)] id: Value) -> Value {
        id
    }

    /// Uses one pipe on the route and on the parameter.
    #[get("both/:id")]
    #[use_pipes(Both2)]
    fn both(&self, #[param("id", Both2)] id: Value) -> Value {
        id
    }
}

/// Serves the controller with the pipes.
#[module(controllers = [PipedController])]
struct PipedModule;

/// OE5-a: the pipe of one parameter is not replaced: overriding it fails like an override that hit nothing, and says
/// so. A pipe that is also used on the route is replaced there and stays on the parameter.
#[tokio::test]
async fn oe5_a_a_pipe_of_one_parameter() {
    start_journal();
    let message = testing_error(
        Test::create_testing_module::<PipedModule>()
            .override_pipe::<OnlyOnParameter>()
            .use_value(FakePipe)
            .compile()
            .await,
    );
    assert!(message.contains("override_pipe"), "{message}");
    assert!(message.contains("OnlyOnParameter"), "{message}");

    by_macro(
        Test::create_testing_module::<PipedModule>(),
        "/piped/both/1",
    )
    .await;
    assert_eq!(events(), ["real pipe", "real pipe"]);
    let builder = Test::create_testing_module::<PipedModule>()
        .override_pipe::<Both2>()
        .use_value(FakePipe);
    by_macro(builder, "/piped/both/1").await;
    assert_eq!(events(), ["fake pipe", "real pipe"]);
}

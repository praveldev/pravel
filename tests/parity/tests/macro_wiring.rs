//! Providers, imports and exports of macro modules: rules W1 to W14.
//!
//! W1-d, W5-a and the plain forms of W8-b and W8-c are in `crates/macros/tests/module.rs`.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/injector/instance-loader.ts` (providers, then injectables,
//! then controllers), `packages/core/injector/injector.ts` (dependencies first, own module before imports),
//! `packages/core/scanner.ts` (`insertProvider` for the `APP_*` tokens).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{cell::RefCell, fmt, pin::pin, sync::Arc};

use pravel::{Identity, prelude::*};
use pravel_parity::*;

/// Defines a class whose constructor records `create <name>` and keeps its dependencies.
macro_rules! class {
    ($name:ident($($field:ident: $dependency:ty),*)) => {
        /// Class that records its creation.
        struct $name { $($field: Arc<$dependency>),* }

        #[injectable]
        impl $name {
            /// Records the creation.
            fn new($($field: Arc<$dependency>),*) -> Self {
                record(concat!("create ", stringify!($name)));
                Self { $($field),* }
            }
        }
    };
}

class!(Database());
class!(Repository(database: Database));
class!(Service(repository: Repository, database: Database));
class!(Unused());

/// Controller using the same provider as the service.
struct ServiceController {
    database: Arc<Database>,
    service: Arc<Service>,
}

#[controller("service")]
impl ServiceController {
    /// Creates the controller.
    fn new(database: Arc<Database>, service: Arc<Service>) -> Self {
        record("create ServiceController");
        Self { database, service }
    }

    /// Tells whether every class received the same database.
    #[get]
    fn is_shared(&self) -> bool {
        Arc::ptr_eq(&self.database, &self.service.database)
            && Arc::ptr_eq(&self.database, &self.service.repository.database)
    }
}

/// Providers in reverse dependency order.
#[module(
    controllers = [ServiceController],
    providers = [Service, Repository, Unused, Database],
)]
struct ServiceModule;

/// W1-a: a provider used by a service, its dependency and the controller is one instance.
#[tokio::test]
async fn w1_a_one_instance() {
    let router = serve::<ServiceModule>().await;
    let answer = call("GET", "/service").send(&router).await;
    assert_eq!(answer.plain(), (200, "true"));
}

/// W6-a: providers are created dependencies first, although they are declared the other way round.
#[tokio::test]
async fn w6_a_dependencies_first() {
    launch::<ServiceModule>().await;
    let events = take_journal();
    let expected = ["create Database", "create Repository", "create Service"];
    assert_eq!(events[..3], expected);
}

/// W6-b: a provider that nothing uses is created once.
#[tokio::test]
async fn w6_b_unused_provider() {
    launch::<ServiceModule>().await;
    let events = take_journal();
    let count = events
        .iter()
        .filter(|event| *event == "create Unused")
        .count();
    assert_eq!(count, 1);
}

/// Error that is not one of pravel.
#[derive(Debug)]
struct Refused;

impl fmt::Display for Refused {
    /// Describes the failure.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("connection refused")
    }
}

impl std::error::Error for Refused {}

/// Defines a class whose constructor has the given form.
macro_rules! constructor {
    ($name:ident, [$($asyncness:tt)?], $output:ty, $value:expr) => {
        /// Class with one form of constructor.
        #[derive(Debug, PartialEq)]
        struct $name(u8);

        #[injectable]
        impl $name {
            /// Creates the instance.
            $($asyncness)? fn new() -> $output {
                $value
            }
        }
    };
}

constructor!(Plain, [], Self, Self(1));
constructor!(Later, [async], Self, Self(2));
constructor!(Fallible, [], Result<Self>, Ok(Self(3)));
constructor!(Connecting, [async], Result<Self, Refused>, Ok(Self(4)));

/// Every form of constructor.
#[module(
    providers = [Plain, Later, Fallible, Connecting],
    exports = [Plain, Later, Fallible, Connecting],
)]
struct ConstructorsModule;

/// W1-b: `new` may be `async`, return a `Result`, or both, with any error type.
#[tokio::test]
async fn w1_b_forms_of_constructors() {
    let app = launch::<ConstructorsModule>().await;
    assert_eq!(*app.get::<Plain>(), Plain(1));
    assert_eq!(*app.get::<Later>(), Later(2));
    assert_eq!(*app.get::<Fallible>(), Fallible(3));
    assert_eq!(*app.get::<Connecting>(), Connecting(4));
}

/// Class that cannot be created. Implements every trait a component may need.
struct Failing;

#[injectable]
impl Failing {
    /// Records the attempt and fails.
    async fn new() -> Result<Self, Refused> {
        record("try Failing");
        Err(Refused)
    }
}

impl CanActivate for Failing {
    /// Never called.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Class with a dependency that cannot be created.
struct NeedsFailing;

#[injectable]
impl NeedsFailing {
    /// Never called.
    fn new(_: Arc<Failing>) -> Self {
        record("create NeedsFailing");
        Self
    }
}

/// Hooks of the classes created before the failure.
#[injectable]
struct Hooked;
journal_hooks!(Hooked => "Hooked");

/// Module whose second provider fails.
#[module(providers = [Hooked, Failing, Unused])]
struct FailingProviderModule;

/// W1-c: a failing constructor aborts the creation with the name of the module; later providers are not created and
/// no hook runs.
#[tokio::test]
async fn w1_c_failing_constructor() {
    let error = launch_error::<FailingProviderModule>().await;
    assert_eq!(
        error,
        ("FailingProviderModule", "connection refused".to_owned())
    );
    assert_eq!(take_journal(), ["try Failing"]);
}

/// W1-f: a constructor that several providers need is tried once; those that need it are not created.
#[tokio::test]
async fn w1_f_failing_dependency_is_tried_once() {
    /// Class that also needs the failing one.
    struct AlsoNeedsFailing;

    #[injectable]
    impl AlsoNeedsFailing {
        /// Never called.
        fn new(_: Arc<Failing>, _: Arc<NeedsFailing>) -> Self {
            record("create AlsoNeedsFailing");
            Self
        }
    }

    /// The failing provider stands last.
    #[module(providers = [AlsoNeedsFailing, NeedsFailing, Failing])]
    struct NeedingModule;

    let error = launch_error::<NeedingModule>().await;
    assert_eq!(error, ("NeedingModule", "connection refused".to_owned()));
    assert_eq!(take_journal(), ["try Failing"]);
}

/// W1-g: a class fails the creation of the application in every other role too: global component, enhancer and
/// controller.
#[tokio::test]
async fn w1_g_failing_class_in_every_role() {
    /// Uses the failing guard.
    #[injectable]
    struct GuardedController;

    #[controller]
    #[use_guards(Failing)]
    impl GuardedController {}

    /// Cannot be created.
    struct FailingController;

    #[controller]
    impl FailingController {
        /// Records the attempt and fails.
        fn new() -> Result<Self> {
            record("try FailingController");
            Err(InternalServerErrorException::new("no controller").into())
        }
    }

    /// Fails with a global component.
    #[module(providers = [{ provide: APP_GUARD, use_class: Failing }])]
    struct AppGuardModule;

    /// Fails with an enhancer.
    #[module(controllers = [GuardedController], providers = [Unused])]
    struct EnhancerModule;

    /// Fails with a controller.
    #[module(controllers = [FailingController], providers = [Unused])]
    struct ControllerModule;

    let refused = "connection refused".to_owned();
    let error = launch_error::<AppGuardModule>().await;
    assert_eq!(error, ("AppGuardModule", refused.clone()));
    let error = launch_error::<EnhancerModule>().await;
    assert_eq!(error, ("EnhancerModule", refused));
    assert_eq!(take_journal(), ["create Unused", "try Failing"]);
    let error = launch_error::<ControllerModule>().await;
    assert_eq!(error, ("ControllerModule", "no controller".to_owned()));
    assert_eq!(take_journal(), ["create Unused", "try FailingController"]);
}

thread_local! {
    /// Gate at which [`Slow`] waits.
    static GATE: RefCell<Gate> = RefCell::new(Gate::default());
}

/// Class whose constructor takes time.
struct Slow;

#[injectable]
impl Slow {
    /// Waits until the test opens the gate.
    async fn new() -> Self {
        record("start Slow");
        let gate = GATE.with_borrow(Gate::clone);
        gate.pass().await;
        record("create Slow");
        Self
    }
}

/// Class that needs the slow one.
struct NeedsSlow;

#[injectable]
impl NeedsSlow {
    /// Records the creation.
    fn new(_: Arc<Slow>) -> Self {
        record("create NeedsSlow");
        Self
    }
}

/// The class that waits stands after its user and before one that does not need it.
#[module(providers = [NeedsSlow, Slow, Unused])]
struct SlowModule;

/// W6-d: creation waits for a slow constructor: its users and the later providers come after it.
/// Known difference: NestJS creates the providers of a module concurrently (`Promise.all` in `instance-loader.ts`), so
/// `Unused` would not wait there.
#[tokio::test]
async fn w6_d_slow_constructor() {
    start_journal();
    let gate = Gate::default();
    GATE.set(gate.clone());
    let mut creation = pin!(Factory::create::<SlowModule>());
    assert!(poll_once(creation.as_mut()).await.is_none());
    assert_eq!(take_journal(), ["start Slow"]);
    gate.open(1);
    within("creation", creation).await.unwrap();
    let expected = ["create Slow", "create NeedsSlow", "create Unused"];
    assert_eq!(take_journal(), expected);
}

/// Type that is a provider 16 times over.
type Many = [Arc<Database>; 16];

/// Class with as many parameters as allowed.
struct Greedy(Many);

#[injectable]
impl Greedy {
    /// Keeps all parameters.
    #[allow(clippy::too_many_arguments)]
    fn new(
        a: Arc<Database>,
        b: Arc<Database>,
        c: Arc<Database>,
        d: Arc<Database>,
        e: Arc<Database>,
        f: Arc<Database>,
        g: Arc<Database>,
        h: Arc<Database>,
        i: Arc<Database>,
        j: Arc<Database>,
        k: Arc<Database>,
        l: Arc<Database>,
        m: Arc<Database>,
        n: Arc<Database>,
        o: Arc<Database>,
        p: Arc<Database>,
    ) -> Self {
        Self([a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p])
    }
}

/// W1-e: `new` takes 16 parameters, and a provider taken several times is one instance.
#[tokio::test]
async fn w1_e_sixteen_parameters() {
    /// Creates the class.
    #[module(providers = [Greedy, Database], exports = [Greedy])]
    struct GreedyModule;

    let greedy = launch::<GreedyModule>().await.get::<Greedy>();
    let [first, others @ ..] = &greedy.0;
    assert!(others.iter().all(|other| Arc::ptr_eq(first, other)));
}

/// Records that a value is created.
fn value(name: &str) -> u8 {
    record(format!("create {name}"));
    0
}

/// Guard that records its creation.
struct OrderGuard;

#[injectable]
impl OrderGuard {
    /// Records the creation.
    fn new() -> Self {
        record("create OrderGuard");
        Self
    }
}

impl CanActivate for OrderGuard {
    /// Allows every request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Controller that records its creation.
struct OrderController;

#[controller]
#[use_guards(OrderGuard)]
impl OrderController {
    /// Records the creation.
    fn new() -> Self {
        record("create OrderController");
        Self
    }
}

/// W7-a: a module creates its values, then its providers and global components, then the enhancers, then the
/// controllers, whatever the order of the entries.
#[tokio::test]
async fn w7_a_order_of_creation() {
    /// Lists the entries in another order.
    #[module(
        controllers = [OrderController],
        providers = [
            Database,
            { provide: APP_GUARD, use_class: AppGuard },
            Repository,
            { provide: u8, use_value: value("value 1") },
            { provide: i8, use_value: value("value 2") as i8 },
        ],
    )]
    struct OrderModule;

    /// Global guard that records its creation.
    struct AppGuard;

    #[injectable]
    impl AppGuard {
        /// Records the creation.
        fn new() -> Self {
            record("create APP_GUARD");
            Self
        }
    }

    impl CanActivate for AppGuard {
        /// Allows every request.
        async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
            Ok(true)
        }
    }

    launch::<OrderModule>().await;
    let expected = [
        "create value 1",
        "create value 2",
        "create Database",
        "create APP_GUARD",
        "create Repository",
        "create OrderGuard",
        "create OrderController",
    ];
    assert_eq!(take_journal(), expected);
}

/// Token of the providers below.
trait Clock: Send + Sync {
    /// Returns the time.
    fn now(&self) -> u8;
}

impl Clock for u8 {
    /// Returns the number.
    fn now(&self) -> u8 {
        *self
    }
}

/// Clock with a dependency.
struct SystemClock {
    offset: Arc<u8>,
}

#[injectable]
impl SystemClock {
    /// Records the creation.
    fn new(offset: Arc<u8>) -> Self {
        record("create SystemClock");
        Self { offset }
    }
}

impl Clock for SystemClock {
    /// Returns the offset.
    fn now(&self) -> u8 {
        *self.offset
    }
}

/// User of a clock behind its trait.
struct Alarm {
    clock: Arc<dyn Clock>,
}

#[injectable]
impl Alarm {
    /// Keeps the clock.
    fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock }
    }
}

/// W8-a: a class behind a trait has its own dependencies injected, and its users take the trait.
#[tokio::test]
async fn w8_a_use_class_behind_a_trait() {
    /// Provides the clock by class.
    #[module(
        providers = [
            Alarm,
            { provide: dyn Clock, use_class: SystemClock },
            { provide: u8, use_value: 7 },
        ],
        exports = [Alarm, dyn Clock],
    )]
    struct ClassModule;

    let app = launch::<ClassModule>().await;
    assert!(Arc::ptr_eq(&app.get::<Alarm>().clock, &app.get()));
    assert_eq!(app.get::<Alarm>().clock.now(), 7);
    assert_eq!(take_journal(), ["create SystemClock"]);
}

/// W8-b: a value can stand behind a trait.
#[tokio::test]
async fn w8_b_use_value_behind_a_trait() {
    /// Provides the clock by value.
    #[module(providers = [{ provide: dyn Clock, use_value: 5_u8 }, Alarm], exports = [Alarm])]
    struct ValueModule;

    let app = launch::<ValueModule>().await;
    assert_eq!(app.get::<Alarm>().clock.now(), 5);
}

/// Chooses a clock at run time.
async fn choose_clock(fast: Arc<bool>) -> Result<Arc<dyn Clock>> {
    record("choose");
    Ok(if *fast {
        Arc::new(9_u8)
    } else {
        Arc::new(1_u8)
    })
}

/// W8-c: a factory chooses the implementation of a trait and runs once for all users.
#[tokio::test]
async fn w8_c_use_factory_behind_a_trait() {
    /// Second user of the clock.
    struct Timer(Arc<dyn Clock>);

    #[injectable]
    impl Timer {
        /// Keeps the clock.
        fn new(clock: Arc<dyn Clock>) -> Self {
            Self(clock)
        }
    }

    /// Provides the clock by factory.
    #[module(
        providers = [
            Alarm,
            Timer,
            { provide: dyn Clock, use_factory: choose_clock, inject: [bool] },
            { provide: bool, use_value: true },
        ],
        exports = [Alarm, Timer],
    )]
    struct FactoryModule;

    let app = launch::<FactoryModule>().await;
    assert_eq!(app.get::<Alarm>().clock.now(), 9);
    assert!(Arc::ptr_eq(
        &app.get::<Alarm>().clock,
        &app.get::<Timer>().0
    ));
    assert_eq!(take_journal(), ["choose"]);
}

/// W8-e: the error of a factory, and of the `?` inside a closure, aborts the creation.
#[tokio::test]
async fn w8_e_failing_factory() {
    /// Has a factory that fails.
    #[module(providers = [Unused, { provide: u16, use_factory: || async { Ok("x".parse::<u16>()?) } }])]
    struct FailingFactoryModule;

    let error = launch_error::<FailingFactoryModule>().await;
    assert_eq!(
        error,
        (
            "FailingFactoryModule",
            "invalid digit found in string".to_owned()
        )
    );
}

/// Exports a clock and its offset.
#[module(
    providers = [SystemClock, { provide: u8, use_value: 7 }],
    exports = [SystemClock, u8],
)]
struct ClockModule;

/// W8-d: `use_existing` gives the instance of its target, which may come from an import.
#[tokio::test]
async fn w8_d_use_existing_of_an_import() {
    /// Gives the imported clock a second token.
    #[module(
        imports = [ClockModule],
        providers = [
            { provide: dyn Clock, use_existing: SystemClock },
            Alarm,
        ],
        exports = [Alarm, SystemClock],
    )]
    struct AliasModule;

    let app = launch::<AliasModule>().await;
    let target: Arc<dyn Clock> = app.get::<SystemClock>();
    assert!(Arc::ptr_eq(&app.get::<Alarm>().clock, &target));
    assert_eq!(take_journal(), ["create SystemClock"]);
}

thread_local! {
    /// Number given to the last [`Numbered`].
    static LAST: RefCell<usize> = const { RefCell::new(0) };
}

/// Component that knows which instance it is.
struct Numbered(usize);

#[injectable]
impl Numbered {
    /// Takes the next number.
    fn new() -> Self {
        Self(LAST.with_borrow_mut(|last| {
            *last += 1;
            *last
        }))
    }
}

impl CanActivate for Numbered {
    /// Records the number and allows the request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("numbered {}", self.0));
        Ok(true)
    }
}

/// Answers every request.
#[injectable]
struct OkController;

#[controller]
impl OkController {
    /// Answers with the argument.
    #[get(":id")]
    fn index(&self, #[param("id")] id: Value) -> Value {
        id
    }

    /// Always fails.
    #[get("fail")]
    fn fail(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// W11-a: `APP_GUARD` entries run in the order of `providers`, before `use_global_guards`. `use_existing` is the
/// instance of the provider, `use_class` one of its own.
#[tokio::test]
async fn w11_a_app_guards() {
    /// Has a global guard of every form.
    #[module(
        controllers = [OkController],
        providers = [
            { provide: APP_GUARD, use_class: Numbered },
            { provide: APP_GUARD, use_existing: Numbered },
            { provide: APP_GUARD, use_value: Step::<'V', 1> },
            Numbered,
        ],
        exports = [Numbered],
    )]
    struct GuardsModule;

    LAST.set(0);
    let mut app = launch::<GuardsModule>().await;
    app.use_global_guards(Step::<'G', 1>);
    let router = start(&mut app).await;
    call("GET", "/1").send(&router).await;
    let provider = app.get::<Numbered>().0;
    let own = 3 - provider;
    let expected = [
        format!("numbered {own}"),
        format!("numbered {provider}"),
        "guard V1".to_owned(),
        "guard G1".to_owned(),
    ];
    assert_eq!(take_journal(), expected);
}

/// Global interceptor, pipe and filter that records the database it received.
struct Tracing(Arc<Database>);

#[injectable]
impl Tracing {
    /// Keeps the database.
    fn new(database: Arc<Database>) -> Self {
        Self(database)
    }
}

impl Tracing {
    /// Records the kind of the call and the address of the database.
    fn trace(&self, kind: &str) {
        record(format!("{kind} {:p}", Arc::as_ptr(&self.0)));
    }
}

impl Interceptor for Tracing {
    /// Records the call. Fails when the handler fails.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        self.trace("interceptor");
        next.handle().await
    }
}

impl PipeTransform for Tracing {
    type Output = Value;

    /// Records the call and returns the value.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        self.trace("pipe");
        Ok(value)
    }
}

impl ExceptionFilter for Tracing {
    type Exception = NotFoundException;

    /// Records the call and answers.
    async fn catch(&self, _: &NotFoundException, _: &ArgumentsHost) -> Result<Reply> {
        self.trace("filter");
        Ok(Reply::data("filtered"))
    }
}

/// W11-b: global interceptors, pipes and filters receive the shared providers and apply to every route.
#[tokio::test]
async fn w11_b_other_app_components() {
    /// Has the other global components.
    #[module(
        controllers = [OkController],
        providers = [
            { provide: APP_INTERCEPTOR, use_class: Tracing },
            { provide: APP_PIPE, use_class: Tracing },
            { provide: APP_FILTER, use_class: Tracing },
            Database,
        ],
        exports = [Database],
    )]
    struct ComponentsModule;

    let mut app = launch::<ComponentsModule>().await;
    let router = start(&mut app).await;
    start_journal();
    call("GET", "/1").send(&router).await;
    let answer = call("GET", "/fail").send(&router).await;
    assert_eq!(answer.plain(), (404, "filtered"));
    let database = format!("{:p}", Arc::as_ptr(&app.get::<Database>()));
    let kinds = ["interceptor", "pipe", "interceptor", "filter"];
    assert_eq!(
        take_journal(),
        kinds.map(|kind| format!("{kind} {database}"))
    );
}

/// Lowest module of a chain.
#[module(providers = [Database], exports = [Database])]
struct DatabaseModule;

/// Middle of the chain. Re-exports what it imported.
#[module(imports = [DatabaseModule], providers = [Repository], exports = [Repository, Database])]
struct RepositoryModule;

/// Top of the chain.
#[module(imports = [RepositoryModule], providers = [Service], exports = [Service])]
struct TopModule {
    service: Arc<Service>,
    database: Arc<Database>,
}

/// W12-a: each module of a chain uses the exports of the one below, and all share one database.
#[tokio::test]
async fn w12_a_chain_of_modules() {
    let service = launch::<TopModule>().await.get::<Service>();
    assert!(Arc::ptr_eq(&service.database, &service.repository.database));
    let expected = ["create Database", "create Repository", "create Service"];
    assert_eq!(take_journal(), expected);
}

/// W13-a: two imports may export the same type when nothing in the module needs it.
#[tokio::test]
async fn w13_a_unused_double_export() {
    /// Imports the database twice.
    #[module(imports = [DatabaseModule, RepositoryModule], providers = [Unused])]
    struct DoubleModule;

    launch::<DoubleModule>().await;
    let expected = ["create Database", "create Repository", "create Unused"];
    assert_eq!(take_journal(), expected);
}

/// W14-a: an own provider, a trait and an imported provider can be exported, and stay the shared instances.
#[tokio::test]
async fn w14_a_kinds_of_exports() {
    /// Exports one provider of every origin.
    #[module(
        imports = [ClockModule],
        providers = [{ provide: dyn Clock, use_existing: SystemClock }, Database, Repository],
        exports = [dyn Clock, SystemClock, Database, Repository],
    )]
    struct ExportingModule;

    let app = launch::<ExportingModule>().await;
    assert!(Arc::ptr_eq(&app.get::<Repository>().database, &app.get()));
    let clock: Arc<dyn Clock> = app.get::<SystemClock>();
    assert!(Arc::ptr_eq(&clock, &app.get::<dyn Clock>()));
}

impl OnModuleInit for TopModule {
    /// Records whether the fields of the module are the shared providers.
    async fn on_module_init(&self) -> Result<()> {
        let shared = Arc::ptr_eq(&self.database, &self.service.database);
        record(format!("shared: {shared}"));
        Ok(())
    }
}

/// W14-b: the fields of the module are injected, also from an import, and its hook can read them.
#[tokio::test]
async fn w14_b_module_fields() {
    let mut app = launch::<TopModule>().await;
    start_journal();
    app.init().await.unwrap();
    assert_eq!(take_journal(), ["shared: true"]);
}

/// W5-b: the pipes of the framework can be named as classes without being provided (section 2.2 of the spec).
#[tokio::test]
async fn w5_b_framework_pipes_are_injectable() {
    /// Uses the three pipes of the framework as classes.
    #[injectable]
    struct PipesController;

    #[controller]
    #[use_pipes(Identity)]
    impl PipesController {
        /// Returns both numbers.
        #[get(":id/:flag")]
        fn index(
            &self,
            #[param("id", ParseIntPipe)] id: i64,
            #[param("flag", ParseBoolPipe)] flag: bool,
        ) -> String {
            format!("{id} {flag}")
        }
    }

    /// Serves the controller.
    #[module(controllers = [PipesController])]
    struct PipesModule;

    let router = serve::<PipesModule>().await;
    let answer = call("GET", "/5/true").send(&router).await;
    assert_eq!(answer.plain(), (200, "5 true"));
}

/// W8-g: a closure is a value for a function type, also behind an alias. It needs no parameter types, because the token
/// gives them.
#[tokio::test]
async fn w8_g_closures_as_values() {
    /// Alias of a function type.
    type Length = dyn Fn(&str) -> usize + Send + Sync;

    /// Provides closures.
    #[module(providers = [
        { provide: Length, use_value: |text| text.len() },
        { provide: dyn Fn(&str) -> &str + Send + Sync, use_value: |text| text.trim() },
        { provide: dyn std::ops::Fn(u8) -> u8 + Send + Sync, use_value: {
            let step = 2;
            move |number| number + step
        } },
    ])]
    struct ClosureModule {
        length: Arc<Length>,
        trim: Arc<dyn Fn(&str) -> &str + Send + Sync>,
        add: Arc<dyn Fn(u8) -> u8 + Send + Sync>,
    }

    let module = ClosureModule::create(()).await.unwrap();
    assert_eq!((module.length)("cat"), 3);
    assert_eq!((module.trim)(" cat "), "cat");
    assert_eq!((module.add)(1), 3);
}

/// W11-c: the `APP_*` tokens may be written with their path, in every form of provider.
#[tokio::test]
async fn w11_c_app_tokens_by_path() {
    /// Controller with one route.
    #[injectable]
    struct PathController;

    #[controller]
    impl PathController {
        /// Does nothing.
        #[get]
        fn index(&self) {}
    }

    /// Registers three guards and an interceptor.
    #[module(
        controllers = [PathController],
        providers = [
            { provide: pravel::APP_GUARD, use_class: Step<'A', 1> },
            { provide: ::pravel::APP_GUARD, use_value: Step::<'B', 2> },
            { provide: pravel::APP_GUARD, use_existing: Step<'C', 3> },
            { provide: pravel::APP_INTERCEPTOR, use_class: Step<'A', 1> },
            Step<'C', 3>,
        ],
    )]
    struct PathModule;

    let router = serve::<PathModule>().await;
    call("GET", "/").send(&router).await;
    let expected = ["guard A1", "guard B2", "guard C3", "before A1", "after A1"];
    assert_eq!(take_journal(), expected);
}

/// W4-a: every field of an `#[injectable]` struct gets its provider, and shares it with a class that has a `new`.
#[tokio::test]
async fn w4_a_fields_are_injected() {
    /// Private fields only, two of one type.
    #[injectable]
    struct Fields {
        first: Arc<Database>,
        repository: Arc<Repository>,
        second: Arc<Database>,
    }

    /// Lists the user before its dependencies.
    #[module(providers = [Fields, Repository, Database])]
    struct FieldsModule {
        fields: Arc<Fields>,
        repository: Arc<Repository>,
        database: Arc<Database>,
    }

    start_journal();
    let module = FieldsModule::create(()).await.unwrap();
    assert_eq!(take_journal(), ["create Database", "create Repository"]);
    assert!(Arc::ptr_eq(&module.fields.first, &module.database));
    assert!(Arc::ptr_eq(&module.fields.second, &module.database));
    assert!(Arc::ptr_eq(&module.fields.repository, &module.repository));
    assert!(Arc::ptr_eq(&module.repository.database, &module.database));
}

/// W4-b: structs of every shape are created.
#[tokio::test]
async fn w4_b_shapes_of_structs() {
    /// Unit struct.
    #[injectable]
    struct Unit;

    /// Braces without fields.
    #[injectable]
    struct Braces {}

    /// Parentheses without fields.
    #[injectable]
    struct Parentheses();

    /// Tuple struct.
    #[injectable]
    struct Pair(Arc<Database>, Arc<Unit>);

    /// Lists the classes.
    #[module(providers = [Pair, Parentheses, Braces, Unit, Database])]
    struct ShapesModule {
        unit: Arc<Unit>,
        braces: Arc<Braces>,
        parentheses: Arc<Parentheses>,
        pair: Arc<Pair>,
        database: Arc<Database>,
    }

    let module = ShapesModule::create(()).await.unwrap();
    let (Unit, Braces {}, Parentheses()) = (&*module.unit, &*module.braces, &*module.parentheses);
    assert!(Arc::ptr_eq(&module.pair.0, &module.database));
    assert!(Arc::ptr_eq(&module.pair.1, &module.unit));
}

/// W4-c: a generic struct is a provider of its own for each type.
#[tokio::test]
async fn w4_c_generic_struct() {
    /// Type with a name.
    trait Entity {
        /// The name.
        const NAME: &'static str;
    }

    /// First entity, also the default.
    struct Cat;
    impl Entity for Cat {
        const NAME: &'static str = "cat";
    }

    /// Second entity.
    struct Dog;
    impl Entity for Dog {
        const NAME: &'static str = "dog";
    }

    /// Rows of an entity.
    struct Rows<T>(std::marker::PhantomData<T>);

    #[injectable]
    impl<T: Entity + Send + Sync + 'static> Rows<T> {
        /// Records the creation.
        fn new() -> Self {
            record(format!("create Rows {}", T::NAME));
            Self(std::marker::PhantomData)
        }
    }

    /// Bounds, a `where` clause, a const parameter and defaults.
    #[injectable]
    struct Table<T: Entity + Send = Cat, const SIZE: usize = 4>
    where
        T: Sync + 'static,
    {
        rows: Arc<Rows<T>>,
        database: Arc<Database>,
    }

    impl<T: Entity + Send + Sync + 'static, const SIZE: usize> Table<T, SIZE> {
        /// Describes the table.
        fn describe(&self) -> String {
            let std::marker::PhantomData = self.rows.0;
            format!("{} {SIZE}", T::NAME)
        }
    }

    /// Lists the class for two types.
    #[module(providers = [Table, Table<Dog, 8>, Rows<Cat>, Rows<Dog>, Database])]
    struct TablesModule {
        cats: Arc<Table>,
        dogs: Arc<Table<Dog, 8>>,
    }

    start_journal();
    let module = TablesModule::create(()).await.unwrap();
    let expected = ["create Rows cat", "create Database", "create Rows dog"];
    assert_eq!(take_journal(), expected);
    let (cats, dogs) = (&module.cats, &module.dogs);
    assert_eq!([cats.describe(), dogs.describe()], ["cat 4", "dog 8"]);
    assert!(Arc::ptr_eq(&cats.database, &dogs.database));
}

/// W4-d: the types of fields may be `Reflector`, a trait or an alias, and a field may have a raw name.
#[tokio::test]
async fn w4_d_kinds_of_fields() {
    /// Trait with one method.
    trait Ticker: Send + Sync {
        /// Returns a number.
        fn tick(&self) -> u8;
    }
    impl Ticker for Database {
        /// Returns 1.
        fn tick(&self) -> u8 {
            1
        }
    }

    /// Alias of a whole field type.
    type SharedDatabase = Arc<Database>;

    /// One field of every kind.
    #[injectable]
    struct Kinds {
        reflector: Reflector,
        ticker: Arc<dyn Ticker>,
        database: SharedDatabase,
        r#type: Arc<Repository>,
    }

    /// Lists the classes.
    #[module(providers = [Kinds, { provide: dyn Ticker, use_existing: Database }, Database, Repository])]
    struct KindsModule {
        kinds: Arc<Kinds>,
        database: Arc<Database>,
    }

    let module = KindsModule::create(()).await.unwrap();
    let Reflector = module.kinds.reflector;
    assert_eq!(module.kinds.ticker.tick(), 1);
    assert!(Arc::ptr_eq(&module.kinds.database, &module.database));
    assert!(Arc::ptr_eq(&module.kinds.r#type.database, &module.database));
}

/// W4-d: a struct may have 16 fields.
#[tokio::test]
async fn w4_d_sixteen_fields() {
    /// Alias that keeps the struct short.
    type D = Arc<Database>;

    /// The largest class.
    #[rustfmt::skip]
    #[injectable]
    struct Large(D, D, D, D, D, D, D, D, D, D, D, D, D, D, D, Arc<Repository>);

    /// Lists the classes.
    #[module(providers = [Large, Database, Repository])]
    struct LargeModule {
        large: Arc<Large>,
    }

    let module = LargeModule::create(()).await.unwrap();
    let Large(a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, last) = &*module.large;
    let all = [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o];
    assert!(all.iter().all(|one| Arc::ptr_eq(one, &last.database)));
}

/// W4-e: a `new` next to an `#[injectable]` struct is not called. Known difference from NestJS (section 3.6 of the spec).
#[tokio::test]
async fn w4_e_new_is_not_called() {
    /// Its fields are injected.
    #[injectable]
    struct Skipped {
        database: Arc<Database>,
    }

    impl Skipped {
        /// Records its call.
        fn new(database: Arc<Database>) -> Self {
            record("Skipped::new");
            Self { database }
        }
    }

    /// Lists the classes.
    #[module(providers = [Skipped, Database])]
    struct SkippedModule {
        skipped: Arc<Skipped>,
    }

    start_journal();
    let module = SkippedModule::create(()).await.unwrap();
    assert_eq!(take_journal(), ["create Database"]);
    Skipped::new(module.skipped.database.clone());
    assert_eq!(take_journal(), ["Skipped::new"]);
}

/// Provider that cannot be created.
struct Broken;

#[injectable]
impl Broken {
    /// Always fails.
    fn new() -> Result<Self> {
        record("create Broken");
        Err(ConflictException::new("broken").into())
    }
}

/// Defines the same service in one form, with a module that works and one that fails.
macro_rules! subject {
    ($form:ident, { $($class:tt)* }) => {
        /// One form of the service.
        mod $form {
            use super::*;

            $($class)*

            journal_hooks!([T: Send + Sync + 'static] Subject<T> => "Subject");

            /// Its dependency can be created.
            #[module(providers = [Subject<Database>, Database])]
            pub(super) struct GoodModule;

            /// Its dependency fails.
            #[module(providers = [Subject<Broken>, Broken, Database])]
            pub(super) struct BadModule;
        }
    };
}

subject!(subject_as_struct, {
    /// Service whose fields are injected.
    #[injectable]
    pub(super) struct Subject<T: Send + Sync + 'static> {
        #[allow(dead_code)]
        dependency: Arc<T>,
    }
});

subject!(subject_by_hand, {
    /// Service that is injectable without macros.
    pub(super) struct Subject<T: Send + Sync + 'static> {
        #[allow(dead_code)]
        dependency: Arc<T>,
    }

    impl<T: Send + Sync + 'static> pravel::Injectable for Subject<T> {
        type Dependencies = (Arc<T>,);

        /// Creates the service. Never fails.
        async fn inject((dependency,): Self::Dependencies) -> Result<Self> {
            Ok(Self { dependency })
        }
    }
});

/// What one form of the service does: events of a whole run, then module, message and events of the failed creation.
#[derive(Debug, PartialEq)]
struct Behaviour {
    events: Vec<String>,
    failure: (&'static str, String),
    events_until_failure: Vec<String>,
}

/// Runs `Good` from creation to shutdown, and `Bad` until it fails.
async fn behaviour<Good: Module, Bad: Module>() -> Behaviour {
    let mut app = launch::<Good>().await;
    app.init().await.unwrap();
    app.close().await.unwrap();
    let events = take_journal();
    let failure = launch_error::<Bad>().await;
    Behaviour {
        events,
        failure,
        events_until_failure: take_journal(),
    }
}

/// W4-f: a struct whose fields are injected behaves like a hand-written `Injectable`: same events, same error.
#[tokio::test]
async fn w4_f_same_as_by_hand() {
    use subject_as_struct as macros;
    use subject_by_hand as hand;

    let by_hand = behaviour::<hand::GoodModule, hand::BadModule>().await;
    let expected = [
        "create Database",
        "Subject on_module_init",
        "Subject on_application_bootstrap",
        "Subject on_module_destroy",
        "Subject before_application_shutdown",
        "Subject on_application_shutdown",
    ];
    assert_eq!(by_hand.events, expected);
    assert_eq!(by_hand.failure, ("BadModule", "broken".to_owned()));
    assert_eq!(by_hand.events_until_failure, ["create Broken"]);
    let by_macro = behaviour::<macros::GoodModule, macros::BadModule>().await;
    assert_eq!(by_macro, by_hand);
}

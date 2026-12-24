//! Lifecycle hooks found by the macros: rules H1 to H4. H1-c is also in `crates/macros/tests/module.rs`.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/hooks/on-module-init.hook.ts` and
//! `packages/core/hooks/utils/get-instances-grouped-by-hierarchy-level.ts` (order by dependency level, one call per
//! instance), `integration/hooks/e2e/on-module-init.spec.ts`.
//! Known difference (H2): NestJS sorts controllers and enhancers into the same levels as the providers, so a controller
//! without dependencies initializes before a provider that has some. pravel runs all providers first.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{marker::PhantomData, sync::Arc};

use pravel::prelude::*;
use pravel_parity::*;

/// Hooks that run during `init`, in phase order.
const INIT: [&str; 2] = ["on_module_init", "on_application_bootstrap"];

/// Hooks that run during `close`, in phase order.
const SHUTDOWN: [&str; 3] = [
    "on_module_destroy",
    "before_application_shutdown",
    "on_application_shutdown",
];

/// Lists the events of phases that each run for all `names`, in order.
fn phases(names: &[&str], hooks: &[&str]) -> Vec<String> {
    let of_hook = |hook| names.iter().map(move |name| format!("{name} {hook}"));
    hooks.iter().flat_map(of_hook).collect()
}

/// Runs an application from creation to shutdown and returns the events.
async fn run<M: Module>() -> Vec<String> {
    let mut app = launch::<M>().await;
    app.init().await.unwrap();
    app.close().await.unwrap();
    take_journal()
}

/// Checks that the hooks of `init` run in the order of `names`, and those of `close` in that of `closing`.
#[track_caller]
fn assert_hooks(events: &[String], names: &[&str], closing: &[&str]) {
    let mut expected = phases(names, &INIT);
    expected.extend(phases(closing, &SHUTDOWN));
    assert_eq!(events, expected);
}

/// Defines a class with the five hooks and the given dependencies.
macro_rules! hooked {
    ($name:ident($($dependency:ty),*)) => {
        /// Class with five hooks.
        struct $name;

        #[injectable]
        impl $name {
            /// Creates the class.
            fn new($(_: Arc<$dependency>),*) -> Self {
                Self
            }
        }

        journal_hooks!($name => stringify!($name));
    };
}

hooked!(Database());
hooked!(Service(Database));

/// Token of a class behind a trait.
trait Clock: Send + Sync {}

hooked!(SystemClock());
impl Clock for SystemClock {}

/// Defines a guard with the five hooks.
macro_rules! hooked_guard {
    ($($name:ident),+) => {$(
        hooked!($name());

        impl CanActivate for $name {
            /// Allows every request.
            async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
                Ok(true)
            }
        }
    )+};
}

hooked_guard!(GlobalGuard, RouteGuard);

/// Controller with hooks and an enhancer that has some.
#[injectable]
struct HookedController;

#[controller("hooked")]
impl HookedController {
    /// Uses the guard.
    #[get]
    #[use_guards(RouteGuard)]
    fn index(&self) {}
}

/// Module with a component of every kind.
#[module(
    controllers = [HookedController],
    providers = [
        { provide: APP_GUARD, use_class: GlobalGuard },
        Service,
        { provide: dyn Clock, use_class: SystemClock },
        Database,
    ],
)]
struct EveryModule;

journal_hooks!(HookedController => "Controller", EveryModule => "Module");

/// H1-a: all five hooks run once on a provider, a class behind a trait, a global guard, a controller, an enhancer
/// class and the module. Providers come first by depth, then global components, controllers, enhancers, the module.
#[tokio::test]
async fn h1_a_every_kind_of_class() {
    let names = [
        "SystemClock",
        "Database",
        "Service",
        "GlobalGuard",
        "Controller",
        "RouteGuard",
        "Module",
    ];
    let closing = [
        "RouteGuard",
        "Controller",
        "GlobalGuard",
        "Service",
        "Database",
        "SystemClock",
        "Module",
    ];
    assert_hooks(&run::<EveryModule>().await, &names, &closing);
}

/// H1-b: of a type with one hook, only that one runs.
#[tokio::test]
async fn h1_b_single_hook() {
    /// Class with one hook.
    #[injectable]
    struct Single;

    impl BeforeApplicationShutdown for Single {
        /// Records the call.
        async fn before_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
            record("single");
            Ok(())
        }
    }

    /// Provides the class.
    #[module(providers = [Single])]
    struct SingleModule;

    assert_eq!(run::<SingleModule>().await, ["single"]);
}

/// Second controller using the same guard.
#[injectable]
struct OtherController;

#[controller("other")]
#[use_guards(RouteGuard)]
impl OtherController {
    /// Uses the guard a second time.
    #[get]
    #[use_guards(RouteGuard)]
    fn index(&self) {}
}

/// H1-c: the hooks of an enhancer class shared by two controllers run once.
#[tokio::test]
async fn h1_c_shared_enhancer() {
    /// Lists both controllers.
    #[module(controllers = [HookedController, OtherController])]
    struct SharedModule;

    let order = ["Controller", "RouteGuard"];
    let closing = ["RouteGuard", "Controller"];
    assert_hooks(&run::<SharedModule>().await, &order, &closing);
}

/// H1-d: a hand-written module that registers the hooks of an enhancer itself, for a macro controller, still runs them
/// once.
#[tokio::test]
async fn h1_d_enhancer_registered_by_hand() {
    /// Hand-written module.
    struct ByHand {
        controller: Arc<OtherController>,
        guard: Arc<RouteGuard>,
    }

    impl Module for ByHand {
        type Imports = ();

        /// Creates the controller and its guard. Never fails.
        async fn create((): ()) -> Result<Self> {
            Ok(Self {
                controller: Arc::new(OtherController {}),
                guard: Arc::new(RouteGuard::new()),
            })
        }

        /// Registers the hooks of the guard before and after the controller.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.on_module_init(&self.guard);
            module.controller(&self.controller, (self.guard.clone(),));
            module.on_module_destroy(&self.guard);
        }
    }

    let expected = ["RouteGuard"];
    assert_hooks(&run::<ByHand>().await, &expected, &expected);
}

/// Every form of provider that has a concrete type.
#[module(providers = [
    { provide: Database, use_factory: || async { Ok(Database) } },
    { provide: SystemClock, use_value: SystemClock },
])]
struct FormsModule;

/// H1-e: hooks are found on instances made by a value and by a factory, when the token is their type. Values come
/// first: nothing they are made of is a provider.
#[tokio::test]
async fn h1_e_values_and_factories() {
    let order = ["SystemClock", "Database"];
    let closing = ["Database", "SystemClock"];
    assert_hooks(&run::<FormsModule>().await, &order, &closing);
}

/// H1-f: a factory that returns the instance of another provider does not make its hooks run again. NestJS: "should
/// call onModuleInit once when a factory provider returns another provider" in `on-module-init.spec.ts`.
#[tokio::test]
async fn h1_f_factory_returning_a_provider() {
    /// Gives the clock a second token by factory.
    #[module(
        providers = [
            SystemClock,
            {
                provide: dyn Clock,
                use_factory: |clock: Arc<SystemClock>| async move { Ok(clock as Arc<dyn Clock>) },
                inject: [SystemClock],
            },
        ],
        exports = [SystemClock, dyn Clock],
    )]
    struct SecondTokenModule;

    let app = launch::<SecondTokenModule>().await;
    let clock: Arc<dyn Clock> = app.get::<SystemClock>();
    assert!(Arc::ptr_eq(&clock, &app.get()));
    let expected = ["SystemClock"];
    assert_hooks(&run::<SecondTokenModule>().await, &expected, &expected);
}

/// Holds the database of the module below.
struct Handle(Arc<Database>);

#[injectable]
impl Handle {
    /// Keeps the database.
    fn new(database: Arc<Database>) -> Self {
        Self(database)
    }
}

/// H1-h: when two modules provide one instance, each runs its hooks: the instances are compared within a module only,
/// as in NestJS (`callModuleInitHook` builds its groups for one module).
#[tokio::test]
async fn h1_h_instance_provided_by_two_modules() {
    /// Creates the database, but exports only the handle.
    #[module(providers = [Handle, Database], exports = [Handle])]
    struct OwnerModule;

    /// Provides the database of the handle.
    #[module(
        imports = [OwnerModule],
        providers = [{
            provide: Database,
            use_factory: |handle: Arc<Handle>| async move { Ok(handle.0.clone()) },
            inject: [Handle],
        }],
        exports = [Handle, Database],
    )]
    struct SecondModule;

    let app = launch::<SecondModule>().await;
    assert!(Arc::ptr_eq(&app.get::<Handle>().0, &app.get()));
    let expected = ["Database", "Database"];
    assert_hooks(&run::<SecondModule>().await, &expected, &expected);
}

/// Generic guard with hooks.
struct Audit<T>(PhantomData<T>);

#[injectable]
impl<T: Send + Sync + 'static> Audit<T> {
    /// Creates the guard.
    fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: Send + Sync + 'static> CanActivate for Audit<T> {
    /// Allows every request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

journal_hooks!([T: Send + Sync + 'static] Audit<T> => format!("Audit<{}>", std::any::type_name::<T>()));

/// Generic controller whose guard depends on its parameter.
struct CrudController<T>(PhantomData<T>);

#[controller(std::any::type_name::<T>())]
#[use_guards(Audit<T>)]
impl<T: Send + Sync + 'static> CrudController<T> {
    /// Creates the controller.
    fn new() -> Self {
        Self(PhantomData)
    }

    /// Answers with nothing.
    #[get]
    fn index(&self) {}
}

/// H1-g: the hooks of a generic enhancer of a generic controller are found, once for each type.
#[tokio::test]
async fn h1_g_generic_enhancer() {
    /// Lists the controller for two types.
    #[module(controllers = [CrudController<u8>, CrudController<u16>])]
    struct CrudModule;

    let order = ["Audit<u8>", "Audit<u16>"];
    let closing = ["Audit<u16>", "Audit<u8>"];
    assert_hooks(&run::<CrudModule>().await, &order, &closing);
}

/// Controller that needs the service.
struct ServiceController;

#[controller]
impl ServiceController {
    /// Creates the controller.
    fn new(_: Arc<Service>) -> Self {
        Self
    }
}

/// Providers in the wrong order.
#[module(controllers = [ServiceController], providers = [Service, Database])]
struct ServiceModule;

journal_hooks!(ServiceController => "Controller", ServiceModule => "Module");

/// H2-a: a dependency initializes before its user and shuts down after it, whatever the order of `providers`.
#[tokio::test]
async fn h2_a_dependencies_first() {
    let names = ["Database", "Service", "Controller", "Module"];
    let closing = ["Controller", "Service", "Database", "Module"];
    assert_hooks(&run::<ServiceModule>().await, &names, &closing);
}

hooked!(Child());
hooked!(Host(Child));
hooked!(Composition(Child, Host));

/// H2-b: the order follows the longest chain of dependencies. NestJS: "should sort components within a single module by
/// injection hierarchy" in `on-module-init.spec.ts`, which has the same three classes.
#[tokio::test]
async fn h2_b_longest_chain() {
    /// Lists the user first.
    #[module(providers = [Composition, Host, Child])]
    struct HierarchyModule;

    let order = ["Child", "Host", "Composition"];
    let closing = ["Composition", "Host", "Child"];
    assert_hooks(&run::<HierarchyModule>().await, &order, &closing);
}

/// H2-c: a class that depends on another through a factory and an alias still comes after it.
#[tokio::test]
async fn h2_c_chain_through_factory_and_alias() {
    /// Needs the clock behind its trait.
    struct Alarm;

    #[injectable]
    impl Alarm {
        /// Creates the class.
        fn new(_: Arc<dyn Clock>) -> Self {
            Self
        }
    }
    journal_hooks!(Alarm => "Alarm");

    /// The chain is: clock, alias, alarm, and database, factory, service.
    #[module(providers = [
        Alarm,
        { provide: Service, use_factory: |_: Arc<Database>| async { Ok(Service) }, inject: [Database] },
        { provide: dyn Clock, use_existing: SystemClock },
        SystemClock,
        Database,
    ])]
    struct ChainModule;

    let order = ["SystemClock", "Database", "Service", "Alarm"];
    let closing = ["Alarm", "Service", "Database", "SystemClock"];
    assert_hooks(&run::<ChainModule>().await, &order, &closing);
}

/// Exports a provider with hooks.
#[module(providers = [SystemClock], exports = [SystemClock])]
struct ClockModule;

/// H3-a: the hooks of a provider with an alias run once, also when the alias is in another module.
#[tokio::test]
async fn h3_a_alias() {
    /// Has an alias of an own provider and one of an import.
    #[module(
        imports = [ClockModule],
        providers = [
            { provide: dyn Clock, use_existing: SystemClock },
            { provide: dyn Send + Sync, use_existing: Database },
            Database,
        ],
        exports = [SystemClock],
    )]
    struct AliasModule;

    let order = ["SystemClock", "Database"];
    let closing = ["Database", "SystemClock"];
    assert_hooks(&run::<AliasModule>().await, &order, &closing);
}

/// H4-a: hooks are not found on an instance that a factory returns as a trait (known limit). NestJS finds them, because
/// it looks at the instance.
#[tokio::test]
async fn h4_a_factory_behind_a_trait() {
    /// Hides the class.
    #[module(providers = [{
        provide: dyn Clock,
        use_factory: || async { Ok(Arc::new(SystemClock) as Arc<dyn Clock>) },
    }])]
    struct HiddenModule;

    assert!(run::<HiddenModule>().await.is_empty());
}

/// H4-d: hooks are not found on a value whose token is an alias of a trait type (known limit): the macro sees a name,
/// not `dyn`. The value itself is injected.
#[tokio::test]
async fn h4_d_value_behind_an_alias_of_a_trait() {
    /// Hides `dyn` from the macro.
    type AnyClock = dyn Clock;

    /// Provides a value under the alias.
    #[module(providers = [{ provide: AnyClock, use_value: SystemClock }])]
    struct AliasedModule {
        clock: Arc<dyn Clock>,
    }

    let module = AliasedModule::create(()).await.unwrap();
    assert_eq!(Arc::strong_count(&module.clock), 2);
    assert!(run::<AliasedModule>().await.is_empty());
}

hooked_guard!(ValueGuard);

/// H1-i: the hooks of a value behind a trait and of a global guard given as a value run once. The value comes among the
/// providers, before those created later, and the guard after all providers although it is listed first.
#[tokio::test]
async fn h1_i_values_behind_a_trait_and_as_a_guard() {
    /// Lists the guard, a class with a dependency, and the value.
    #[module(providers = [
        { provide: APP_GUARD, use_value: ValueGuard },
        Service,
        Database,
        { provide: dyn Clock, use_value: SystemClock },
    ])]
    struct ValuesModule;

    let names = ["SystemClock", "Database", "Service", "ValueGuard"];
    let closing = ["ValueGuard", "Service", "Database", "SystemClock"];
    assert_hooks(&run::<ValuesModule>().await, &names, &closing);
}

/// H2-d: provider, global guard, both controllers, the enhancer of the first controller, module. Shutdown runs in
/// reverse, with the module still last.
#[tokio::test]
async fn h2_d_controllers_before_enhancers() {
    /// Controller with an enhancer class.
    #[injectable]
    struct FirstController;

    #[controller("first")]
    #[use_guards(RouteGuard)]
    impl FirstController {}

    /// Controller without enhancers.
    #[injectable]
    struct SecondController;

    #[controller("second")]
    impl SecondController {}

    /// Lists the components in another order than the hooks run.
    #[module(
        controllers = [FirstController, SecondController],
        providers = [{ provide: APP_GUARD, use_class: GlobalGuard }, Database],
    )]
    struct OrderModule;

    journal_hooks!(FirstController => "First", SecondController => "Second", OrderModule => "Module");

    let names = [
        "Database",
        "GlobalGuard",
        "First",
        "Second",
        "RouteGuard",
        "Module",
    ];
    let closing = [
        "RouteGuard",
        "Second",
        "First",
        "GlobalGuard",
        "Database",
        "Module",
    ];
    assert_hooks(&run::<OrderModule>().await, &names, &closing);
}

/// Generic provider.
struct Repository<T>(PhantomData<T>);

#[injectable]
impl<T: Send + Sync + 'static> Repository<T> {
    /// Creates the repository.
    fn new() -> Self {
        Self(PhantomData)
    }
}

journal_hooks!([T: Clone + Send + Sync + 'static] Repository<T> => "Repository");

/// H4-b: a hook whose bound the type does not meet is not found (known limit); it is found for a type that does.
#[tokio::test]
async fn h4_b_hook_with_a_bound() {
    /// Type that is not `Clone`.
    struct Unique;

    /// Has a repository without hooks.
    #[module(providers = [Repository<Unique>])]
    struct UniqueModule;

    /// Has a repository with hooks.
    #[module(providers = [Repository<u8>])]
    struct CloneModule;

    assert!(run::<UniqueModule>().await.is_empty());
    let expected = ["Repository"];
    assert_hooks(&run::<CloneModule>().await, &expected, &expected);
}

/// H1-j: the hooks of classes whose fields are injected run like those of classes with a `new`: a provider, a guard and
/// a controller, in the order of H2.
#[tokio::test]
async fn h1_j_classes_with_injected_fields() {
    /// Provider with a dependency.
    #[injectable]
    struct FieldService {
        #[allow(dead_code)]
        database: Arc<Database>,
    }

    /// Guard with a dependency.
    #[injectable]
    struct FieldGuard(#[allow(dead_code)] Arc<FieldService>);

    impl CanActivate for FieldGuard {
        /// Allows every request.
        async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
            Ok(true)
        }
    }

    /// Controller with a dependency.
    #[injectable]
    struct FieldController {
        #[allow(dead_code)]
        service: Arc<FieldService>,
    }

    #[controller("fields")]
    #[use_guards(FieldGuard)]
    impl FieldController {}

    journal_hooks!(FieldService => "Service", FieldGuard => "Guard", FieldController => "Controller");

    /// Lists the provider before its dependency.
    #[module(controllers = [FieldController], providers = [FieldService, Database])]
    struct FieldsModule;

    let names = ["Database", "Service", "Controller", "Guard"];
    let closing = ["Guard", "Controller", "Service", "Database"];
    assert_hooks(&run::<FieldsModule>().await, &names, &closing);
}

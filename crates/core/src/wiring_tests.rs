//! Scopes, hooks and the support for generated code, wired by hand (groups W and H of the design notes).

use std::{
    any::type_name,
    cell::RefCell,
    future::Future,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use pravel_common::{
    BeforeApplicationShutdown, BoxFuture, OnApplicationBootstrap, OnApplicationShutdown,
    OnModuleDestroy, OnModuleInit, ParseIntPipe, Result, ShutdownSignal,
};

use crate::{
    __private::*, AppError, ApplicationContext, Controller, ControllerBuilder, Export, Factory,
    Import, Injectable, Module, ModuleBuilder, Own, ProviderCell, Reflector, Resolve, ResolveFrom,
    dependency_depth, inject, module_depth, param, short_type_name,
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

/// Creates an application context without HTTP. Panics when it fails.
async fn start<M: Module>() -> ApplicationContext<M> {
    Factory::create_application_context().await.unwrap()
}

/// Returns the exception of a failed creation of `M`. Panics when it succeeds.
async fn creation_error<M: Module>() -> (&'static str, String) {
    match Factory::create_application_context::<M>().await.err() {
        Some(AppError::Module { module, source }) => (module, source.to_string()),
        other => panic!("expected a module error, got {other:?}"),
    }
}

/// Defines a class whose constructor records its name and keeps its dependencies.
macro_rules! class {
    ($name:ident($($field:ident: $dependency:ty),* $(,)?)) => {
        /// Class that records its creation.
        #[allow(dead_code)]
        struct $name { $($field: $dependency),* }

        impl Injectable for $name {
            type Dependencies = ($($dependency,)*);

            /// Records the creation. Never fails.
            async fn inject(($($field,)*): Self::Dependencies) -> Result<Self> {
                record(stringify!($name));
                Ok(Self { $($field),* })
            }
        }
    };
}

/// Declares an own provider of a scope: `field: Class`, or `field: Class as Token`.
macro_rules! provide {
    ($scope:ty, $field:ident: $class:ty) => {
        provide!($scope, $field: $class as $class);
    };
    ($scope:ty, $field:ident: $class:ty as $token:ty) => {
        impl Resolve<$token, Own> for $scope {
            const DEPTH: usize =
                dependency_depth::<<$class as Injectable>::Dependencies, Self, _>();

            /// Returns the shared provider, creating it on first use. Fails when its constructor fails.
            fn resolve(&self) -> BoxFuture<'_, Result<Arc<$token>>> {
                Box::pin(async move {
                    let create = async { Ok(Arc::new(inject::<$class, _, _>(self).await?)) };
                    let shared: Arc<$token> = self.$field.get_or_init(create).await?;
                    Ok(shared)
                })
            }
        }
    };
}

/// Makes the exports of the module at position `$index` of the imports visible in a scope.
macro_rules! import {
    ($scope:ty, $index:literal, $field:ident: $module:ty) => {
        impl<T: ?Sized + Send + Sync + 'static> Resolve<T, Import<$index>> for $scope
        where
            $module: Export<T>,
        {
            const DEPTH: usize = 0;

            /// Returns the exported provider. Never fails.
            fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
                Box::pin(std::future::ready(Ok(self.$field.get::<T>())))
            }
        }
    };
}

/// Defines a module without imports that exports one provider it creates.
macro_rules! exporting_module {
    ($module:ident, $provider:ty) => {
        /// Module exporting one provider.
        struct $module(Arc<$provider>);

        impl Module for $module {
            type Imports = ();

            /// Creates the provider. Never fails.
            async fn create((): ()) -> Result<Self> {
                Ok(Self(Arc::new(inject::<$provider, _, _>(&()).await?)))
            }
        }

        impl Export<$provider> for $module {
            /// Returns the shared provider.
            fn export(&self) -> Arc<$provider> {
                self.0.clone()
            }
        }
    };
}

/// Shorthand for an empty cell.
fn cell<T: ?Sized + Send + Sync + 'static>() -> ProviderCell<T> {
    ProviderCell::new()
}

/// Resolves `T` in a scope. Panics when it cannot be created.
async fn get<T: ?Sized + Send + Sync + 'static, V>(scope: &impl Resolve<T, V>) -> Arc<T> {
    scope.resolve().await.unwrap()
}

class!(Database());
class!(Logger());
class!(Repository(database: Arc<Database>));
class!(Service(repository: Arc<Repository>, database: Arc<Database>));
exporting_module!(DatabaseModule, Database);
exporting_module!(LoggerModule, Logger);

/// Scope with its providers in reverse dependency order.
#[derive(Default)]
struct ServiceScope {
    service: ProviderCell<Service>,
    repository: ProviderCell<Repository>,
    database: ProviderCell<Database>,
}
provide!(ServiceScope, service: Service);
provide!(ServiceScope, repository: Repository);
provide!(ServiceScope, database: Database);

/// W1-a, W6-a: one instance per provider, created dependencies first whatever the order of use.
#[tokio::test]
async fn w1_a_w6_a_shared_and_created_in_dependency_order() {
    let scope = ServiceScope::default();
    let service = get::<Service, _>(&scope).await;
    let database = get::<Database, _>(&scope).await;
    assert!(Arc::ptr_eq(&service.database, &database));
    assert!(Arc::ptr_eq(&service.repository.database, &database));
    assert_eq!(take_log(), ["Database", "Repository", "Service"]);
}

/// The depth is one more than that of the deepest dependency, and imports have depth 0.
#[test]
fn depth_counts_the_longest_chain() {
    assert_eq!(<ServiceScope as Resolve<Database, Own>>::DEPTH, 1);
    assert_eq!(<ServiceScope as Resolve<Repository, Own>>::DEPTH, 2);
    assert_eq!(<ServiceScope as Resolve<Service, Own>>::DEPTH, 3);
    assert_eq!(<ImportScope as Resolve<Repository, Own>>::DEPTH, 1);
}

/// Scope with one own provider and two imports.
struct ImportScope {
    database: Arc<DatabaseModule>,
    logger: Arc<LoggerModule>,
    repository: ProviderCell<Repository>,
}
import!(ImportScope, 0, database: DatabaseModule);
import!(ImportScope, 1, logger: LoggerModule);
provide!(ImportScope, repository: Repository);

/// Module that creates its provider from an import and re-exports what the import gave it.
struct RepositoryModule {
    repository: Arc<Repository>,
    database: Arc<Database>,
}

impl Module for RepositoryModule {
    type Imports = (Arc<DatabaseModule>, Arc<LoggerModule>);

    /// Creates the repository. Never fails.
    async fn create((database, logger): Self::Imports) -> Result<Self> {
        let scope = ImportScope {
            database,
            logger,
            repository: cell(),
        };
        get::<Logger, _>(&scope).await;
        Ok(Self {
            repository: scope.resolve().await?,
            database: <Arc<Database> as ResolveFrom<_, _>>::resolve_from(&scope).await?,
        })
    }
}

impl Export<Repository> for RepositoryModule {
    /// Returns the shared repository.
    fn export(&self) -> Arc<Repository> {
        self.repository.clone()
    }
}

impl Export<Database> for RepositoryModule {
    /// Returns the database of the imported module.
    fn export(&self) -> Arc<Database> {
        self.database.clone()
    }
}

/// Scope of the last module of the chain.
struct ChainScope {
    repository: Arc<RepositoryModule>,
    database: Arc<DatabaseModule>,
    service: ProviderCell<LoneService>,
}
class!(LoneService(repository: Arc<Repository>));
import!(ChainScope, 0, repository: RepositoryModule);
import!(ChainScope, 1, database: DatabaseModule);
provide!(ChainScope, service: LoneService);

/// Last module of a chain of three. Two of its imports export the database, which it does not use.
struct ChainModule {
    service: Arc<LoneService>,
    database: Arc<Database>,
}

impl Module for ChainModule {
    type Imports = (Arc<RepositoryModule>, Arc<DatabaseModule>);

    /// Creates the service, and gets the database by naming its source. Never fails.
    async fn create((repository, database): Self::Imports) -> Result<Self> {
        let shared = database.get::<Database>();
        let scope = ChainScope {
            repository,
            database,
            service: cell(),
        };
        Ok(Self {
            service: scope.resolve().await?,
            database: shared,
        })
    }
}

/// W12-a, W13-a, W14-a: imports reach the exports of a module only, re-exports keep the instance, and two imports
/// may export the same type as long as nothing needs it from the scope.
#[tokio::test]
async fn w12_a_w13_a_w14_a_imports_and_exports() {
    /// Root comparing what its imports share.
    struct Root;
    impl Module for Root {
        type Imports = (Arc<RepositoryModule>, Arc<ChainModule>);
        /// Checks the instances. Panics when one is not shared.
        async fn create((repository, chain): Self::Imports) -> Result<Self> {
            assert!(Arc::ptr_eq(&chain.service.repository, &repository.get()));
            let database = repository.get::<Database>();
            assert!(Arc::ptr_eq(&chain.database, &database));
            assert!(Arc::ptr_eq(&repository.repository.database, &database));
            record("Root");
            Ok(Self)
        }
    }
    start::<Root>().await;
    let created = ["Database", "Logger", "Repository", "LoneService", "Root"];
    assert_eq!(take_log(), created);
    assert_eq!(module_depth::<Root>(), 4);
}

/// Provider whose constructor fails with an error that pravel does not know.
struct Broken;

impl Injectable for Broken {
    type Dependencies = ();

    /// Always fails.
    async fn inject((): ()) -> Result<Self> {
        record("Broken");
        let _: u8 = "x".parse()?;
        Ok(Self)
    }
}

/// Scope with a provider that fails and one declared after it.
#[derive(Default)]
struct BrokenScope {
    broken: ProviderCell<Broken>,
    logger: ProviderCell<Logger>,
}
provide!(BrokenScope, broken: Broken);
provide!(BrokenScope, logger: Logger);

/// Module whose first provider cannot be created.
struct BrokenModule(Arc<Broken>, Arc<Logger>);

impl Module for BrokenModule {
    type Imports = ();

    /// Fails with the error of the first provider.
    async fn create((): ()) -> Result<Self> {
        let scope = BrokenScope::default();
        Ok(Self(scope.resolve().await?, scope.resolve().await?))
    }

    /// Never reached.
    fn configure(self: &Arc<Self>, _: &mut ModuleBuilder) {
        let _ = (&self.0, &self.1);
        record("configure");
    }
}

/// W1-b, W1-c: a failing constructor aborts creation with the module name; later providers are not created.
#[tokio::test]
async fn w1_c_failing_constructor() {
    let error = creation_error::<BrokenModule>().await;
    assert_eq!(error.0, "BrokenModule");
    assert_eq!(error.1, "invalid digit found in string");
    assert_eq!(take_log(), ["Broken"]);
}

/// Generic provider.
struct Table<T>(T);

impl<T: Default + Send + Sync + 'static> Injectable for Table<T> {
    type Dependencies = ();

    /// Creates an empty table. Never fails.
    async fn inject((): ()) -> Result<Self> {
        Ok(Self(T::default()))
    }
}

/// Scope with two instantiations of one generic provider.
#[derive(Default)]
struct TableScope {
    names: ProviderCell<Table<String>>,
    counts: ProviderCell<Table<u8>>,
}
provide!(TableScope, names: Table<String>);
provide!(TableScope, counts: Table<u8>);

/// W1-d: each instantiation of a generic provider is a provider of its own.
#[tokio::test]
async fn w1_d_generic_provider() {
    let scope = TableScope::default();
    assert_eq!(get::<Table<String>, _>(&scope).await.0, "");
    assert_eq!(get::<Table<u8>, _>(&scope).await.0, 0);
}

/// Type of the sixteen parameters below.
type D = Arc<Database>;
class!(
    Wide(
        a: D,
        b: D,
        c: D,
        d: D,
        e: D,
        f: D,
        g: D,
        h: D,
        i: D,
        j: D,
        k: D,
        l: D,
        m: D,
        n: D,
        o: D,
        p: Reflector,
    )
);

/// Scope of [`Wide`].
#[derive(Default)]
struct WideScope {
    wide: ProviderCell<Wide>,
    database: ProviderCell<Database>,
}
provide!(WideScope, wide: Wide);
provide!(WideScope, database: Database);

/// W1-e, W5-a: 16 parameters, the same provider several times, and a `Reflector` that needs no provider.
#[tokio::test]
async fn w1_e_w5_a_sixteen_parameters() {
    let wide = get::<Wide, _>(&WideScope::default()).await;
    assert!(Arc::ptr_eq(&wide.a, &wide.o));
    assert_eq!(take_log(), ["Database", "Wide"]);
}

/// Trait used as a token.
trait Clock: Send + Sync {
    /// Returns the time.
    fn now(&self) -> u64;
}

class!(SystemClock());

impl Clock for SystemClock {
    /// Returns a fixed time.
    fn now(&self) -> u64 {
        7
    }
}

class!(Alarm(clock: Arc<dyn Clock>));

/// Settings read by a factory.
struct Config {
    port: String,
}

/// Provider made by a factory.
struct Port(u16);

/// Parses the port. Fails when it is not a number.
async fn open_port(config: Arc<Config>) -> Result<Port> {
    record("Port");
    Ok(Port(config.port.parse()?))
}

/// Scope with `use_class`, `use_value`, `use_factory` and `use_existing` in hand-written form.
struct CustomScope {
    alarm: ProviderCell<Alarm>,
    clock: ProviderCell<SystemClock>,
    config: Arc<Config>,
    port: ProviderCell<Port>,
}
provide!(CustomScope, alarm: Alarm);
provide!(CustomScope, clock: SystemClock as dyn Clock);

impl Resolve<Config, Own> for CustomScope {
    const DEPTH: usize = 0;

    /// Returns the value. Never fails.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<Config>>> {
        Box::pin(std::future::ready(Ok(self.config.clone())))
    }
}

impl Resolve<Port, Own> for CustomScope {
    const DEPTH: usize = dependency_depth::<(Arc<Config>,), Self, _>();

    /// Runs the factory on first use. Fails when it fails.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<Port>>> {
        Box::pin(self.port.get_or_init(async {
            let config = <Self as Resolve<Config, _>>::resolve(self).await?;
            finish_factory::<Port, _>(open_port(config)).await
        }))
    }
}

/// Second token for the clock.
trait Ticker: Send + Sync {}
impl Ticker for Alarm {}

impl Resolve<dyn Ticker, Own> for CustomScope {
    const DEPTH: usize = dependency_depth::<(Arc<Alarm>,), Self, _>();

    /// Returns the alarm under another token. Fails when it cannot be created.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<dyn Ticker>>> {
        Box::pin(async move {
            let shared: Arc<dyn Ticker> = <Self as Resolve<Alarm, _>>::resolve(self).await?;
            Ok(shared)
        })
    }
}

/// Creates the scope of the custom providers with this port.
fn custom_scope(port: &str) -> CustomScope {
    let port = port.to_owned();
    CustomScope {
        alarm: cell(),
        clock: cell(),
        config: Arc::new(Config { port }),
        port: cell(),
    }
}

/// W8-a to W8-d: class behind a trait, value, factory and alias. Each factory and constructor runs once.
#[tokio::test]
async fn w8_custom_providers() {
    let scope = custom_scope("80");
    let alarm = get::<Alarm, _>(&scope).await;
    assert_eq!(alarm.clock.now(), 7);
    assert!(Arc::ptr_eq(
        &alarm.clock,
        &get::<dyn Clock, _>(&scope).await
    ));
    let ticker = get::<dyn Ticker, _>(&scope).await;
    assert!(std::ptr::addr_eq(Arc::as_ptr(&ticker), Arc::as_ptr(&alarm)));
    let port = get::<Port, _>(&scope).await;
    assert_eq!(port.0, 80);
    assert!(Arc::ptr_eq(&port, &get::<Port, _>(&scope).await));
    assert_eq!(take_log(), ["SystemClock", "Alarm", "Port"]);
}

/// W8-c: the error of a factory reaches whoever needs its provider.
#[tokio::test]
async fn w8_c_failing_factory() {
    let result = <CustomScope as Resolve<Port, Own>>::resolve(&custom_scope("x")).await;
    let message = result.err().map(|error| error.to_string());
    assert_eq!(message.as_deref(), Some("invalid digit found in string"));
}

/// W8-c: a factory may return the token, an `Arc` or a `Box`, and its closure needs no return type.
#[tokio::test]
async fn w8_c_factory_results() {
    let parse = |text: &'static str| async move { Ok(Port(text.parse()?)) };
    let port = finish_factory::<Port, _>(parse("1")).await;
    assert_eq!(port.unwrap().0, 1);
    let shared = async { Ok(Arc::new(SystemClock {}) as Arc<dyn Clock>) };
    let clock = finish_factory::<dyn Clock, _>(shared).await;
    assert_eq!(clock.unwrap().now(), 7);
    let boxed = async { Ok(Box::new(SystemClock {}) as Box<dyn Clock>) };
    let clock = finish_factory::<dyn Clock, _>(boxed).await;
    assert_eq!(clock.unwrap().now(), 7);
}

/// A failed creation leaves the cell empty, so the next call tries again instead of waiting.
#[tokio::test]
async fn cell_is_usable_after_a_failure() {
    let cell = cell::<u8>();
    let failed = cell.get_or_init(async { Err(std::fmt::Error.into()) });
    assert!(failed.await.is_err());
    let created = cell.get_or_init(async { Ok(Arc::new(1)) }).await;
    assert_eq!(*created.unwrap(), 1);
    let kept = cell.get_or_init(async { Ok(Arc::new(2)) }).await;
    assert_eq!(*kept.unwrap(), 1);
}

/// Dropping a creation that has started frees the cell, also for someone already waiting for it.
#[tokio::test]
async fn cell_is_usable_after_a_cancellation() {
    let cell = cell::<u8>();
    let mut context = Context::from_waker(Waker::noop());
    let mut waiting = pin!(cell.get_or_init(async { Ok(Arc::new(2)) }));
    {
        let mut cancelled = pin!(cell.get_or_init(std::future::pending()));
        assert!(cancelled.as_mut().poll(&mut context).is_pending());
        assert!(waiting.as_mut().poll(&mut context).is_pending());
    }
    // Polled by hand: a deadlock would be `Pending`, not a test that hangs.
    match waiting.as_mut().poll(&mut context) {
        Poll::Ready(created) => assert_eq!(*created.unwrap(), 2),
        Poll::Pending => panic!("the cell is still locked"),
    }
}

/// Implements all five hooks; each records its short name and the type.
macro_rules! all_hooks {
    ($($target:ident)+) => {$(
        impl OnModuleInit for $target {
            /// Records the call. Never fails.
            async fn on_module_init(&self) -> Result<()> {
                record(concat!("init ", stringify!($target)));
                Ok(())
            }
        }
        impl OnApplicationBootstrap for $target {
            /// Records the call. Never fails.
            async fn on_application_bootstrap(&self) -> Result<()> {
                record(concat!("bootstrap ", stringify!($target)));
                Ok(())
            }
        }
        impl OnModuleDestroy for $target {
            /// Records the call. Never fails.
            async fn on_module_destroy(&self) -> Result<()> {
                record(concat!("destroy ", stringify!($target)));
                Ok(())
            }
        }
        impl BeforeApplicationShutdown for $target {
            /// Records the call. Never fails.
            async fn before_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
                record(concat!("before ", stringify!($target)));
                Ok(())
            }
        }
        impl OnApplicationShutdown for $target {
            /// Records the call. Never fails.
            async fn on_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
                record(concat!("shutdown ", stringify!($target)));
                Ok(())
            }
        }
    )+};
}

/// Schedules every hook the type of `$target` has.
macro_rules! detect_hooks {
    ($target:expr, $module:expr) => {
        let probe = &HookProbe($target);
        probe.__pravel_detect_on_module_init($module);
        probe.__pravel_detect_on_application_bootstrap($module);
        probe.__pravel_detect_on_module_destroy($module);
        probe.__pravel_detect_before_application_shutdown($module);
        probe.__pravel_detect_on_application_shutdown($module);
    };
}

class!(HookedDatabase());
class!(HookedService(database: Arc<HookedDatabase>));
class!(Guard(database: Arc<HookedDatabase>));
class!(FirstController());
class!(SecondController());
all_hooks!(HookedDatabase HookedService Guard FirstController HookedModule);

/// Implements a controller without routes that uses the guard.
macro_rules! guarded_controller {
    ($($controller:ident)+) => {$(
        impl Controller for $controller {
            type Injectables = (Arc<Guard>, Arc<ParseIntPipe>);

            /// Declares no routes.
            fn routes(_: Self::Injectables) -> ControllerBuilder<Self> {
                ControllerBuilder::new("")
            }

            /// Schedules the hooks of the enhancers.
            fn configure((guard, pipe): &Self::Injectables, module: &mut ModuleBuilder) {
                detect_hooks!(guard, module);
                detect_hooks!(pipe, module);
            }
        }
    )+};
}
guarded_controller!(FirstController SecondController);

/// Scope with the service declared before the database it needs.
#[derive(Default)]
struct HookedScope {
    service: ProviderCell<HookedService>,
    database: ProviderCell<HookedDatabase>,
}
provide!(HookedScope, service: HookedService);
provide!(HookedScope, database: HookedDatabase);

/// Module whose hooks are all found by type.
struct HookedModule {
    service: Arc<HookedService>,
    database: Arc<HookedDatabase>,
    first: Arc<FirstController>,
    first_injectables: <FirstController as Controller>::Injectables,
    second: Arc<SecondController>,
    second_injectables: <SecondController as Controller>::Injectables,
}

impl Module for HookedModule {
    type Imports = ();

    /// Creates the providers, the enhancers, then the controllers. Never fails.
    async fn create((): ()) -> Result<Self> {
        let scope = HookedScope::default();
        let service = scope.resolve().await?;
        let database = scope.resolve().await?;
        let mut enhancers = InjectableCache::default();
        Ok(Self {
            service,
            database,
            first_injectables: enhancers.create(&scope).await?,
            second_injectables: enhancers.create(&scope).await?,
            first: Arc::new(inject(&scope).await?),
            second: Arc::new(inject(&scope).await?),
        })
    }

    /// Registers hooks in order of depth, the guard by hand as well, then the controllers.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        register_by_depth(
            self,
            module,
            [
                (
                    <HookedScope as Resolve<HookedService, Own>>::DEPTH,
                    |this, module| {
                        detect_hooks!(&this.service, module);
                    },
                ),
                (
                    <HookedScope as Resolve<HookedDatabase, Own>>::DEPTH,
                    |this, module| {
                        detect_hooks!(&this.database, module);
                    },
                ),
            ],
        );
        detect_hooks!(&self.first, module);
        detect_hooks!(&self.second, module);
        module.controller(&self.first, self.first_injectables.clone());
        module.on_module_init(&self.first_injectables.0);
        module.controller(&self.second, self.second_injectables.clone());
        detect_hooks!(self, module);
    }
}

/// H1-a, H1-c, H1-d, H2-a, K9-a: dependencies first, then controllers and enhancers, the module last; a guard
/// shared by two controllers and registered by hand is created once and runs each hook once.
#[tokio::test]
async fn h1_h2_hooks_found_by_type() {
    let mut app = start::<HookedModule>().await;
    let log = take_log();
    let order = |prefix: &str, names: &[&str]| -> Vec<String> {
        names.iter().map(|name| format!("{prefix}{name}")).collect()
    };
    let init = [
        "HookedDatabase",
        "HookedService",
        "FirstController",
        "Guard",
        "HookedModule",
    ];
    let created = [
        "HookedDatabase",
        "HookedService",
        "Guard",
        "FirstController",
        "SecondController",
    ];
    let expected = [
        order("", &created),
        order("init ", &init),
        order("bootstrap ", &init),
    ];
    assert_eq!(log, expected.concat());

    app.close().await.unwrap();
    let close = [
        "Guard",
        "FirstController",
        "HookedService",
        "HookedDatabase",
        "HookedModule",
    ];
    let expected = [
        order("destroy ", &close),
        order("before ", &close),
        order("shutdown ", &close),
    ];
    assert_eq!(take_log(), expected.concat());
}

/// The same target registered twice runs once per hook; another instance of the same type runs as well.
#[tokio::test]
async fn hook_target_registered_twice_runs_once() {
    /// Module registering one instance twice and another one once.
    struct Twice([Arc<HookedDatabase>; 2]);
    impl Module for Twice {
        type Imports = ();
        /// Creates both instances. Never fails.
        async fn create((): ()) -> Result<Self> {
            Ok(Self([HookedDatabase {}, HookedDatabase {}].map(Arc::new)))
        }
        /// Registers the first instance twice, through different `Arc`s.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            let Self([first, second]) = &**self;
            module.on_module_init(first).on_module_init(second);
            module.on_module_init(&first.clone());
            module.on_application_shutdown(first);
        }
    }
    let mut app = start::<Twice>().await;
    assert_eq!(take_log(), ["init HookedDatabase", "init HookedDatabase"]);
    app.close().await.unwrap();
    assert_eq!(take_log(), ["shutdown HookedDatabase"]);
}

/// Provider whose hook needs a bound on its parameter.
struct Bounded<T>(T);

impl<T: Clone + Send + Sync + 'static> OnModuleInit for Bounded<T> {
    /// Records the type. Never fails.
    async fn on_module_init(&self) -> Result<()> {
        let _ = self.0.clone();
        record(short_type_name::<T>());
        Ok(())
    }
}

/// H1-b, H4-a, H4-b: only the hooks a type has are found; none on a trait object or when a bound is not met.
#[tokio::test]
async fn h1_b_h4_missing_hooks_are_skipped() {
    /// Module probing three targets.
    struct Probing;
    impl Module for Probing {
        type Imports = ();
        /// Creates nothing. Never fails.
        async fn create((): ()) -> Result<Self> {
            Ok(Self)
        }
        /// Probes a type with one hook, one whose bound is not met, and a trait object.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            detect_hooks!(&Arc::new(Bounded(1_u8)), module);
            detect_hooks!(&Arc::new(Bounded(SystemClock {})), module);
            let hidden: Arc<dyn Clock> = Arc::new(HookedClock);
            detect_hooks!(&hidden, module);
        }
    }
    start::<Probing>().await.close().await.unwrap();
    assert_eq!(take_log(), ["u8"]);
}

/// Clock with hooks, seen only as `dyn Clock`.
struct HookedClock;
all_hooks!(HookedClock);

impl Clock for HookedClock {
    /// Returns zero.
    fn now(&self) -> u64 {
        0
    }
}

/// Equal depths keep the given order; the others are sorted.
#[test]
fn register_by_depth_is_stable() {
    let mut module = ModuleBuilder::new::<BrokenModule>();
    register_by_depth(
        &(),
        &mut module,
        [
            (2, |(), _| record("a")),
            (1, |(), _| record("b")),
            (2, |(), _| record("c")),
            (0, |(), _| record("d")),
        ],
    );
    assert_eq!(take_log(), ["d", "b", "a", "c"]);
}

/// `Result`s and their aliases pass through unchanged, with their own error type; other values are wrapped.
#[test]
fn returned_values() {
    /// Alias that hides a `Result`.
    type Hidden = std::result::Result<u8, u16>;
    let hidden: Hidden = Returned::<Hidden>(Err(5)).__pravel_into_result();
    assert_eq!(hidden, Err(5));
    assert_eq!(Returned(8_u8).__pravel_into_result().unwrap(), 8);
}

/// The support methods stay usable next to a user's trait that is implemented for every type.
#[test]
fn support_methods_beside_a_blanket_trait() {
    /// Trait whose methods have the names of the framework's, without the prefix.
    #[allow(dead_code)]
    trait Extension: Sized {
        /// Same name as the conversion of a return value.
        fn into_result(self) -> Result<Self> {
            Ok(self)
        }
        /// Same name as the detection of a hook.
        fn detect_on_module_init(&self, _: &mut ModuleBuilder) {}
    }
    impl<T> Extension for T {}

    let mut module = ModuleBuilder::new::<BrokenModule>();
    detect_hooks!(&Arc::new(HookedDatabase {}), &mut module);
    assert_eq!(Returned(8_u8).__pravel_into_result().unwrap(), 8);
}

/// The check returns the source it was given.
#[test]
fn argument_keeps_the_source() {
    /// Returns the name of the type of a value.
    fn name_of<T>(_: &T) -> &'static str {
        type_name::<T>()
    }
    let plain = param("id").pipe(ParseIntPipe);
    let expected = name_of(&plain);
    assert_eq!(name_of(&argument::<i64, _>(plain)), expected);
}

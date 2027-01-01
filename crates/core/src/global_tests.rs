//! Global modules written by hand (rules GL1 to GL13 of the design notes).

use std::{cell::RefCell, future::Future, marker::PhantomData, sync::Arc, time::Duration};

use pravel_common::{
    BoxFuture, CanActivate, ExecutionContext, OnModuleDestroy, OnModuleInit, Result,
};

use crate::{
    __private::InjectableList, AppError, ApplicationContext, Export, Factory, Global, Injectable,
    Module, ModuleBuilder, ModuleDepth, ModuleImports, Resolve, ResolveFrom, ViaGlobal, global,
    module::ModuleLoader,
};

thread_local! {
    /// What happened in the current test. Each test runs on its own thread, with a runtime of one thread.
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

/// Creates the modules of `M` and returns the root, for what `get` cannot reach. Panics when it fails.
async fn root<M: Module>() -> Arc<M> {
    ModuleLoader::load_root::<M>().await.unwrap().0
}

/// Creates an application context without HTTP, within a second: a cycle must not hang. Panics when it takes longer.
async fn create<M: Module>() -> Result<ApplicationContext<M>, AppError> {
    let creation = Factory::create_application_context::<M>();
    tokio::time::timeout(Duration::from_secs(1), creation)
        .await
        .expect("the application is created or fails")
}

/// Returns the failed module and its error. Panics when the creation succeeds or fails otherwise.
async fn creation_error<M: Module>() -> (&'static str, String) {
    match create::<M>().await.err() {
        Some(AppError::Module { module, source }) => (module, source.to_string()),
        other => panic!("expected a module error, got {other:?}"),
    }
}

/// The key that `#[global]` declares for one module.
struct Key;

/// A provider of a global module.
struct Database;

/// The global module of [`Database`].
struct DatabaseModule(Arc<Database>);

impl Module for DatabaseModule {
    type Imports = ();

    /// Records the creation. Never fails.
    async fn create((): ()) -> Result<Self> {
        record("create database");
        tokio::task::yield_now().await;
        Ok(Self(Arc::new(Database)))
    }

    /// Registers the hooks of the module.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.on_module_init(self).on_module_destroy(self);
    }
}

impl Global<Key> for Database {
    type Module = DatabaseModule;

    /// Returns the shared `Database`.
    fn export(module: &DatabaseModule) -> Arc<Self> {
        module.0.clone()
    }
}

impl OnModuleInit for DatabaseModule {
    /// Records the hook.
    async fn on_module_init(&self) -> Result<()> {
        record("init database");
        Ok(())
    }
}

impl OnModuleDestroy for DatabaseModule {
    /// Records the hook.
    async fn on_module_destroy(&self) -> Result<()> {
        record("destroy database");
        Ok(())
    }
}

/// Defines a feature module that takes the database in `create` and records its hooks.
macro_rules! user {
    ($name:ident, $init:literal, $destroy:literal) => {
        /// A module that uses the global database without importing it.
        struct $name(Arc<Database>);

        impl Module for $name {
            type Imports = ();

            /// Takes the database. Fails when it cannot be created.
            async fn create((): ()) -> Result<Self> {
                Ok(Self(global::<Database, _>().await?))
            }

            /// Registers the hooks of the module.
            fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                module.on_module_init(self).on_module_destroy(self);
            }
        }

        impl OnModuleInit for $name {
            /// Records the hook.
            async fn on_module_init(&self) -> Result<()> {
                record($init);
                Ok(())
            }
        }

        impl OnModuleDestroy for $name {
            /// Records the hook.
            async fn on_module_destroy(&self) -> Result<()> {
                record($destroy);
                Ok(())
            }
        }
    };
}

user!(Users, "init users", "destroy users");
user!(Cats, "init cats", "destroy cats");

/// A root that imports `I`.
struct Root<I>(I);

impl<I: ModuleImports + Sync> Module for Root<I> {
    type Imports = I;

    /// Keeps the imports. Never fails.
    async fn create(imports: I) -> Result<Self> {
        Ok(Self(imports))
    }
}

/// GL2, GL3 and GL7: one instance, whether the root imports the module first, last or not at all.
#[tokio::test]
async fn a_global_module_is_created_once() {
    type First = Root<(Arc<DatabaseModule>, Arc<Users>, Arc<Cats>)>;
    let app = root::<First>().await;
    let (database, users, cats) = &app.0;
    assert!(Arc::ptr_eq(&database.0, &users.0));
    assert!(Arc::ptr_eq(&database.0, &cats.0));
    assert_eq!(take_log(), ["create database"]);

    type Last = Root<(Arc<Users>, Arc<Cats>, Arc<DatabaseModule>)>;
    let app = root::<Last>().await;
    let (users, _, database) = &app.0;
    assert!(Arc::ptr_eq(&database.0, &users.0));
    assert_eq!(take_log(), ["create database"]);

    let app = root::<Root<(Arc<Users>, Arc<Cats>)>>().await;
    let (users, cats) = &app.0;
    assert!(Arc::ptr_eq(&users.0, &cats.0));
    assert_eq!(take_log(), ["create database"]);
}

/// GL10: an edge to a global module counts as an import, for the init hooks and for the shutdown hooks.
#[tokio::test]
async fn hooks_of_a_global_module_run_around_those_of_its_users() {
    let mut app = create::<Root<(Arc<Users>, Arc<Cats>, Arc<DatabaseModule>)>>()
        .await
        .unwrap();
    app.close().await.unwrap();
    assert_eq!(
        take_log(),
        [
            "create database",
            "init database",
            "init users",
            "init cats",
            "destroy cats",
            "destroy users",
            "destroy database",
        ]
    );
}

/// GL13: the root exports a global provider as any other, for `get`.
#[tokio::test]
async fn the_root_exports_a_global_provider() {
    /// A root that exports the database, which it does not import.
    struct Exporting(Arc<Database>);

    impl Module for Exporting {
        type Imports = ();

        /// Takes the database. Fails when it cannot be created.
        async fn create((): ()) -> Result<Self> {
            Ok(Self(global::<Database, _>().await?))
        }
    }

    impl Export<Database> for Exporting {
        /// Returns the shared `Database`.
        fn export(&self) -> Arc<Database> {
            self.0.clone()
        }
    }

    let app = create::<Exporting>().await.unwrap();
    assert!(Arc::ptr_eq(&app.get::<Database>(), &app.get::<Database>()));
    assert_eq!(take_log().first(), Some(&"create database"));
}

/// The scope of an ordinary module, with the implementation that `#[global]` needs as `#[module]` writes it.
struct Scope;

#[diagnostic::do_not_recommend]
impl<T: ?Sized + Send + Sync + 'static, K: 'static> Resolve<T, ViaGlobal<K>> for Scope
where
    T: Global<K>,
{
    const DEPTH: usize = {
        let _cycle = <<T as Global<K>>::Module as ModuleDepth>::DEPTH;
        0
    };

    /// Returns the provider of the global module. Fails when that cannot be created.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(global::<T, K>())
    }
}

/// GL1: a constructor parameter of an ordinary module takes a global provider, and the compiler finds the source.
#[tokio::test]
async fn a_scope_resolves_a_global_provider() {
    /// A module whose provider comes through its scope.
    struct Feature;

    impl Module for Feature {
        type Imports = ();

        /// Resolves the parameter as generated code does. Fails when it cannot be created.
        async fn create((): ()) -> Result<Self> {
            let _database = <Arc<Database> as ResolveFrom<_, _>>::resolve_from(&Scope).await?;
            Ok(Self)
        }
    }

    create::<Feature>().await.unwrap();
    assert_eq!(take_log().first(), Some(&"create database"));
}

/// A guard that needs a global provider.
struct DatabaseGuard;

impl Injectable for DatabaseGuard {
    type Dependencies = (Arc<Database>,);

    /// Creates the guard. Never fails.
    async fn inject(_: Self::Dependencies) -> Result<Self> {
        Ok(Self)
    }
}

impl CanActivate for DatabaseGuard {
    /// Lets every request through.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// The depth of a list of enhancers is that of its deepest one, so that the constant of a module can count them.
#[test]
fn a_list_of_enhancers_has_a_depth() {
    /// Reads the depth of the list `L` in [`Scope`].
    const fn depth<L: InjectableList<Scope, V>, V>() -> usize {
        L::DEPTH
    }

    assert_eq!(depth::<(), _>(), 0);
    assert_eq!(depth::<(Arc<DatabaseGuard>,), _>(), 1);
    assert_eq!(depth::<(Arc<DatabaseGuard>, Arc<DatabaseGuard>), _>(), 1);
}

/// Defines a global module, generic only so that the macro writes one `Global` implementation for each token, whose
/// `create` takes `$asks` and which imports `$imports`.
macro_rules! looping {
    ($module:ident, $token:ident, $imports:ty $(, asks $asks:ty)?) => {
        /// A global module that is part of a cycle.
        struct $module;

        /// The provider of the module. Not every one is asked for.
        #[allow(dead_code)]
        struct $token;

        impl Module for $module {
            type Imports = $imports;

            /// Takes what the other module provides, when it asks for any. Fails when that cannot be had.
            async fn create(_: Self::Imports) -> Result<Self> {
                $(global::<$asks, _>().await?;)?
                Ok(Self)
            }
        }

        impl Global<Key> for $token {
            type Module = $module;

            /// Returns a new token.
            fn export(_: &$module) -> Arc<Self> {
                Arc::new($token)
            }
        }
    };
}

/// A module that asks for `T`, which closes a cycle.
struct Asking<T>(PhantomData<fn() -> T>);

impl<T: Global<Key>> Module for Asking<T> {
    type Imports = ();

    /// Takes `T`. Fails when it cannot be had.
    async fn create((): ()) -> Result<Self> {
        global::<T, _>().await?;
        Ok(Self(PhantomData))
    }
}

/// A global module whose import asks for it.
struct Looped;

/// Its provider.
struct Loop;

impl Module for Looped {
    type Imports = (Arc<Asking<Loop>>,);

    /// Never runs: the import fails first.
    async fn create(_: Self::Imports) -> Result<Self> {
        Ok(Self)
    }
}

impl Global<Key> for Loop {
    type Module = Looped;

    /// Returns a new token.
    fn export(_: &Looped) -> Arc<Self> {
        Arc::new(Loop)
    }
}

/// GL8: a module that asks for the one that waits for it fails with the names of the cycle.
#[tokio::test]
async fn a_cycle_through_global_is_an_error_with_its_names() {
    let (module, error) = creation_error::<Looped>().await;
    assert_eq!(module, "Asking<Loop>");
    assert_eq!(
        error,
        "`Loop` comes from the global module `Looped`, which is being created: Looped -> Asking<Loop> -> Looped. \
         Give one of them what it needs without the other"
    );
}

looping!(Ping, PingToken, (), asks PongToken);
looping!(Pong, PongToken, (), asks PingToken);

/// GL8: two global modules that ask for each other in `create` fail, and the error of each step is kept.
#[tokio::test]
async fn two_global_modules_that_ask_for_each_other_fail() {
    let (module, error) = creation_error::<Ping>().await;
    assert_eq!(module, "Ping");
    assert_eq!(
        error,
        "module `Pong` could not be created: `PingToken` comes from the global module `Ping`, which is being \
         created: Ping -> Pong -> Ping. Give one of them what it needs without the other"
    );
}

looping!(Imported, ImportedToken, (), asks ImporterToken);
looping!(Importer, ImporterToken, (Arc<Imported>,));

/// GL8: the module that waits can also be met again as an import of the module that is asked for.
#[tokio::test]
async fn a_cycle_through_an_import_is_an_error() {
    let (module, error) = creation_error::<Imported>().await;
    assert_eq!(module, "Imported");
    assert_eq!(
        error,
        "module `Imported` could not be created: a module is asked for while it is being created: Imported -> \
         Importer -> Imported"
    );
}

/// The error of GL9.
const OUTSIDE: &str = "a global provider is taken while the application is created: call `global` in \
                       `Module::create`, and not in a spawned task";

/// GL9: a task that `create` spawned is not part of the creation, and neither is anything after the start.
#[tokio::test]
async fn global_fails_outside_the_creation() {
    /// A module that asks in a spawned task.
    struct Spawning(String);

    impl Module for Spawning {
        type Imports = ();

        /// Keeps the error of the task. Fails when the task cannot be joined.
        async fn create((): ()) -> Result<Self> {
            let task = tokio::spawn(async { global::<Database, _>().await.err() });
            let error = task.await?.map(|error| error.to_string());
            Ok(Self(error.unwrap_or_default()))
        }
    }

    assert_eq!(root::<Spawning>().await.0, OUTSIDE);
    let error = global::<Database, _>().await.err().unwrap();
    assert_eq!(error.to_string(), OUTSIDE);
}

/// Joins two futures that are ready after one more poll each.
async fn join<A: Future, B: Future>(a: A, b: B) -> (A::Output, B::Output) {
    tokio::join!(a, b)
}

/// Two calls for different modules at once keep their own chains, and the hooks their order.
#[tokio::test]
async fn two_global_modules_can_be_asked_for_at_once() {
    /// A module that asks for two global modules at once.
    struct Both;

    impl Module for Both {
        type Imports = ();

        /// Takes both. Fails when one cannot be had.
        async fn create((): ()) -> Result<Self> {
            let (database, token) = join(global::<Database, _>(), global::<AloneToken, _>()).await;
            database?;
            token?;
            Ok(Self)
        }

        /// Registers the hook of the module.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.on_module_init(self);
        }
    }

    impl OnModuleInit for Both {
        /// Records the hook.
        async fn on_module_init(&self) -> Result<()> {
            record("init both");
            Ok(())
        }
    }

    looping!(Alone, AloneToken, ());

    create::<Both>().await.unwrap();
    assert_eq!(
        take_log(),
        ["create database", "init database", "init both"]
    );
}

/// GL8: a failure of the global module reaches the module that asked, with the name of both.
#[tokio::test]
async fn an_error_of_a_global_module_names_it() {
    /// A global module that cannot be created.
    struct Broken;

    /// Its provider.
    struct Token;

    impl Module for Broken {
        type Imports = ();

        /// Always fails.
        async fn create((): ()) -> Result<Self> {
            Err(std::io::Error::other("no connection").into())
        }
    }

    impl Global<Key> for Token {
        type Module = Broken;

        /// Returns a new token.
        fn export(_: &Broken) -> Arc<Self> {
            Arc::new(Token)
        }
    }

    let (module, error) = creation_error::<Asking<Token>>().await;
    assert_eq!(module, "Asking<Token>");
    assert_eq!(error, "module `Broken` could not be created: no connection");
}

thread_local! {
    /// How the next creations of [`FlakyModule`] go: each takes the first entry, and succeeds when there is none.
    static PLAN: RefCell<Vec<Attempt>> = const { RefCell::new(Vec::new()) };
}

/// How one creation of [`FlakyModule`] goes.
#[derive(Clone, Copy)]
enum Attempt {
    /// It returns an error.
    Fails,
    /// It never finishes.
    Hangs,
}

/// A provider whose global module does not always come up.
struct Flaky;

/// The global module of [`Flaky`].
struct FlakyModule(Arc<Flaky>);

impl Module for FlakyModule {
    type Imports = ();

    /// Follows the plan of the test.
    async fn create((): ()) -> Result<Self> {
        match PLAN.with_borrow_mut(Vec::pop) {
            Some(Attempt::Fails) => Err(std::io::Error::other("no database").into()),
            Some(Attempt::Hangs) => std::future::pending().await,
            None => Ok(Self(Arc::new(Flaky))),
        }
    }

    /// Registers the hooks of the module.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.on_module_init(self);
    }
}

impl OnModuleInit for FlakyModule {
    /// Records the hook.
    async fn on_module_init(&self) -> Result<()> {
        record("init flaky");
        Ok(())
    }
}

impl Global<Key> for Flaky {
    type Module = FlakyModule;

    /// Returns the shared `Flaky`.
    fn export(module: &FlakyModule) -> Arc<Self> {
        module.0.clone()
    }
}

/// A module that can do without [`Flaky`]: it gives up on an error and does not wait for long.
struct Optional;

impl Module for Optional {
    type Imports = ();

    /// Asks for `Flaky` and goes on without it.
    async fn create((): ()) -> Result<Self> {
        let asked = global::<Flaky, _>();
        tokio::time::timeout(Duration::from_millis(10), asked)
            .await
            .ok();
        Ok(Self)
    }
}

/// A module that needs [`Flaky`] and asks for it itself.
struct Needs;

impl Module for Needs {
    type Imports = ();

    /// Asks for `Flaky`. Fails when it cannot be had.
    async fn create((): ()) -> Result<Self> {
        global::<Flaky, _>().await?;
        Ok(Self)
    }

    /// Registers the hooks of the module.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.on_module_init(self);
    }
}

impl OnModuleInit for Needs {
    /// Records the hook.
    async fn on_module_init(&self) -> Result<()> {
        record("init needs");
        Ok(())
    }
}

/// Declares a root that only creates its imports.
macro_rules! root_of {
    ($name:ident: $($import:ty),+) => {
        /// A root for a test.
        struct $name;

        impl Module for $name {
            type Imports = ($(Arc<$import>,)+);

            /// Never fails.
            async fn create(_: Self::Imports) -> Result<Self> {
                Ok(Self)
            }
        }
    };
}

root_of!(AsksAgain: Optional, Needs);
root_of!(ImportsAgain: Optional, FlakyModule);
root_of!(Alone: Optional);

/// Creates `M` while the first creation of [`FlakyModule`] goes as `first` says, and returns how many modules the
/// application has and what the init hooks recorded.
async fn after<M: Module>(first: Attempt) -> (usize, Vec<&'static str>) {
    PLAN.set(vec![first]);
    take_log();
    let (_, graph) = ModuleLoader::load_root::<M>().await.unwrap();
    let count = graph.modules().len();
    PLAN.set(vec![first]);
    create::<M>().await.unwrap().close().await.unwrap();
    (count, take_log())
}

/// A failed or dropped creation is tried again by the next one who asks, by injection and by an import, and the hooks
/// keep the order of the imports.
#[tokio::test]
async fn a_failed_or_dropped_module_is_created_again() {
    for first in [Attempt::Fails, Attempt::Hangs] {
        let (count, log) = after::<AsksAgain>(first).await;
        assert_eq!((count, &log[..]), (4, &["init flaky", "init needs"][..]));
        let (count, log) = after::<ImportsAgain>(first).await;
        assert_eq!((count, &log[..]), (3, &["init flaky"][..]));
        // Nobody asks again: nothing of it is left.
        let (count, log) = after::<Alone>(first).await;
        assert_eq!((count, log.len()), (2, 0));
    }
}

/// Whoever asks after a failure gets the error of the module, not one about a cycle.
#[tokio::test]
async fn the_next_one_gets_the_real_error() {
    PLAN.set(vec![Attempt::Fails, Attempt::Fails]);
    let (module, error) = creation_error::<AsksAgain>().await;
    assert!(module.ends_with("Needs"), "{module}");
    assert!(
        error.contains("no database") && !error.contains("being created"),
        "{error}"
    );
    PLAN.set(vec![Attempt::Fails, Attempt::Fails]);
    let (module, error) = creation_error::<ImportsAgain>().await;
    assert!(module.ends_with("FlakyModule"), "{module}");
    assert_eq!(error, "no database");
}

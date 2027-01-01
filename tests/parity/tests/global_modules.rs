//! `#[global]` modules (0.3, `docs/design/0.11-global.md`): rules GL1, GL2, GL3, GL7, GL10 and GL14. Needs the
//! feature `global` of `pravel`.
//!
//! NestJS sources (nestjs/nest, tag v12.8.0): `packages/core/injector/container.ts` (`addModule` gives a global module
//! the distance `Number.MAX_VALUE`; `bindGlobalScope` makes it an import of every module),
//! `packages/core/nest-application-context.ts` (`prioritizeGlobalModules`: the hooks of global modules run before
//! those of all other modules, each after the modules it injects from, and last at shutdown),
//! `integration/injector/e2e/many-global-modules.spec.ts`. In v12.7.4 global modules also run first, but among
//! themselves in the order of registration, whoever uses whom.
//!
//! Not testable here, because they do not compile (tests in `crates/macros/tests/ui_global`): a provider that a
//! global module does not export stays invisible, as in NestJS; a module that provides or imports a type that is also
//! global has two sources (GL4, NestJS prefers the module's own); a global module must import the global module it
//! takes from (GL5, NestJS does not need it).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_parity::*;
use pravel_testing::Test;

/// Records the creation and the two ends of the life of a class.
macro_rules! traced {
    ($(#[$doc:meta])* $class:ident { $($field:ident: $dependency:ident),* }) => {
        $(#[$doc])*
        pub struct $class {
            $($field: Arc<$dependency>),*
        }

        #[injectable]
        impl $class {
            /// Records the creation.
            fn new($($field: Arc<$dependency>),*) -> Self {
                record(concat!("create ", stringify!($class)));
                Self { $($field),* }
            }

            /// Records the hook.
            async fn on_module_init() -> Result<()> {
                record(concat!(stringify!($class), " init"));
                Ok(())
            }

            /// Records the hook.
            async fn on_application_shutdown() -> Result<()> {
                record(concat!(stringify!($class), " shutdown"));
                Ok(())
            }
        }
    };
}

/// Records the two ends of the life of a module class.
macro_rules! traced_module {
    ($module:ident) => {
        #[module]
        impl $module {
            /// Records the hook.
            async fn on_module_init() -> Result<()> {
                record(concat!(stringify!($module), " init"));
                Ok(())
            }

            /// Records the hook.
            async fn on_application_shutdown() -> Result<()> {
                record(concat!(stringify!($module), " shutdown"));
                Ok(())
            }
        }
    };
}

/// The configuration.
pub struct Config {
    value: &'static str,
}

#[injectable]
impl Config {
    /// Records the creation.
    fn new() -> Self {
        record("create Config");
        Self { value: "main" }
    }

    /// Records the hook.
    async fn on_module_init() -> Result<()> {
        record("Config init");
        Ok(())
    }

    /// Records the hook.
    async fn on_application_shutdown() -> Result<()> {
        record("Config shutdown");
        Ok(())
    }
}

traced!(
    /// The database, which needs the configuration.
    Database { config: Config }
);

/// Module of the configuration.
#[global]
#[module(providers = [Config], exports = [Config])]
pub struct ConfigModule;
traced_module!(ConfigModule);

/// Module of the database. It uses another global module, which it has to import (GL5).
#[global]
#[module(imports = [ConfigModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;
traced_module!(DatabaseModule);

traced!(
    /// Uses the database from a module that does not import it.
    CatsService { database: Database }
);

/// Shows what came from the global module.
#[controller("cats")]
impl Cats {
    fn constructor(service: CatsService, database: Database);

    /// Returns the value of the configuration and whether both see one database.
    #[get]
    async fn find() -> String {
        let same = Arc::ptr_eq(&self.database, &self.service.database);
        format!("{} {same}", self.database.config.value)
    }
}

/// A feature that imports nothing.
#[module(controllers = [Cats], providers = [CatsService], exports = [CatsService])]
pub struct CatsModule;
traced_module!(CatsModule);

traced!(
    /// Uses the database from a module that imports it.
    DogsService { database: Database }
);

/// A feature that imports the global module, which changes nothing.
#[module(imports = [DatabaseModule], providers = [DogsService], exports = [DogsService])]
pub struct DogsModule;
traced_module!(DogsModule);

/// Lists the events of one hook for `names`, in order.
fn phase(names: &[&str], hook: &str) -> Vec<String> {
    names.iter().map(|name| format!("{name} {hook}")).collect()
}

/// Initializes and closes a created application, and returns the events of its hooks.
async fn hooks<M: Module>(mut app: App<M, AxumAdapter>) -> Vec<String> {
    start_journal();
    app.init().await.unwrap();
    app.close().await.unwrap();
    take_journal()
}

/// Returns the journal of a run in which the modules start in the order of `names` and stop in the reverse order. The
/// classes of a module stop before the module class.
fn started_and_stopped(names: &[&[&str]]) -> Vec<String> {
    let started = names.concat();
    let stopped: Vec<&str> = names
        .iter()
        .rev()
        .flat_map(|module| {
            let (class, providers) = module.split_last().unwrap();
            providers.iter().rev().chain([class])
        })
        .copied()
        .collect();
    [phase(&started, "init"), phase(&stopped, "shutdown")].concat()
}

/// The classes of the configuration module, the module class last.
const CONFIG: &[&str] = &["Config", "ConfigModule"];
/// The same for the database.
const DATABASE: &[&str] = &["Database", "DatabaseModule"];
/// The same for the cats. The controller has no hooks.
const CATS: &[&str] = &["CatsService", "CatsModule"];

/// GL1: the export of a global module is injected into a provider and a controller of a module that does not import
/// it, and both get one instance, as NestJS does with `bindGlobalScope`.
#[tokio::test]
async fn gl1_a_visible_without_import() {
    /// The root lists the global module.
    #[module(imports = [DatabaseModule, CatsModule])]
    struct Root;

    let router = serve::<Root>().await;
    let answer = call("GET", "/cats").send(&router).await;
    assert_eq!(
        (answer.status, answer.text()),
        (StatusCode::OK, "main true")
    );
}

/// GL2, GL3: with imports in the root and in one feature, and none in another, there is one instance, created once.
#[tokio::test]
async fn gl2_a_one_instance() {
    /// Imports the global module beside the features.
    #[module(imports = [DatabaseModule, CatsModule, DogsModule])]
    struct Root;

    launch::<Root>().await;
    assert_eq!(
        take_journal(),
        [
            "create Config",
            "create Database",
            "create CatsService",
            "create DogsService"
        ]
    );
}

/// GL2, GL3: the two features hold the same database, also when only one of them imports its module.
#[tokio::test]
async fn gl2_b_same_instance_in_both_features() {
    /// Exports what both features hold.
    #[module(imports = [CatsModule, DogsModule], exports = [CatsService, DogsService])]
    struct Root;

    let app = launch::<Root>().await;
    let (cats, dogs) = (app.get::<CatsService>(), app.get::<DogsService>());
    assert!(Arc::ptr_eq(&cats.database, &dogs.database));
    let created = take_journal();
    let databases = created.iter().filter(|event| *event == "create Database");
    assert_eq!(databases.count(), 1, "{created:?}");
}

/// GL10, L1, L2: a global module that only the root imports, and lists after the feature that needs it, initializes
/// before the feature and shuts down after it. NestJS does the same, because global modules run first.
#[tokio::test]
async fn gl10_a_imported_by_the_root_only() {
    /// Lists the feature before the global module.
    #[module(imports = [CatsModule, DatabaseModule])]
    struct Root;
    traced_module!(Root);

    assert_eq!(
        hooks(launch::<Root>().await).await,
        started_and_stopped(&[CONFIG, DATABASE, CATS, &["Root"]])
    );
}

/// GL10: a global module that uses another runs after it and stops before it, whatever the order in the root. NestJS
/// 12.8.0 does the same (`prioritizeGlobalModules`); 12.7.4 kept the order of registration.
#[tokio::test]
async fn gl10_b_global_using_global() {
    /// Lists the user before what it uses.
    #[module(imports = [CatsModule, DatabaseModule, ConfigModule])]
    struct Root;
    traced_module!(Root);

    assert_eq!(
        hooks(launch::<Root>().await).await,
        started_and_stopped(&[CONFIG, DATABASE, CATS, &["Root"]])
    );
}

/// GL7: global modules that no `imports` lists are created by the first that injects, and their hooks run before
/// those of their users. Difference from NestJS on purpose: there, this fails with "can't resolve dependencies".
#[tokio::test]
async fn gl7_a_listed_nowhere() {
    /// Lists only the feature.
    #[module(imports = [CatsModule])]
    struct Root;
    traced_module!(Root);

    assert_eq!(
        hooks(launch::<Root>().await).await,
        started_and_stopped(&[CONFIG, DATABASE, CATS, &["Root"]])
    );
}

/// GL10, a difference from NestJS on purpose: a global module has no precedence over a module that does not use it.
/// `Deep` is farther from the root than the global module, so it starts first and stops last. A user of a global
/// module has an edge to it, and therefore still starts after it and stops before it (`gl10_a`, `gl10_b`).
///
/// NestJS starts every global module before all other modules and stops it after them, because it gives it the
/// distance `Number.MAX_VALUE` (`container.ts`, `prioritizeGlobalModules`). There the order would be `ConfigModule`,
/// `Deep`, `Middle`, `Root`. pravel keeps one rule for all modules, the longest path of imports and injections.
#[tokio::test]
async fn gl10_c_unrelated_module_may_start_before_a_global_one() {
    /// The bottom of a chain.
    #[module()]
    struct Deep;
    traced_module!(Deep);

    /// Imports [`Deep`].
    #[module(imports = [Deep])]
    struct Middle;
    traced_module!(Middle);

    /// Lists the global module and the chain.
    #[module(imports = [ConfigModule, Middle])]
    struct Root;
    traced_module!(Root);

    assert_eq!(
        hooks(launch::<Root>().await).await,
        [
            "Deep init",
            "Config init",
            "ConfigModule init",
            "Middle init",
            "Root init",
            "Root shutdown",
            "Middle shutdown",
            "Config shutdown",
            "ConfigModule shutdown",
            "Deep shutdown",
        ]
    );
}

/// GL14: a test of one feature creates the real global modules, and `override_provider` replaces their provider.
/// Difference from NestJS on purpose: there, the testing module has to import the global module.
#[tokio::test]
async fn gl14_a_override_in_a_feature() {
    start_journal();
    let fake = Database {
        config: Arc::new(Config { value: "fake" }),
    };
    let module = Test::create_testing_module::<CatsModule>()
        .override_provider::<Database>()
        .use_value(Arc::new(fake))
        .compile()
        .await
        .unwrap();
    let service = module.get::<CatsService>().unwrap();
    assert_eq!(service.database.config.value, "fake");
    // The global module and the other global module that it imports are real.
    assert_eq!(take_journal(), ["create Config", "create CatsService"]);
}

/// The same application without macros.
mod by_hand {
    use super::*;

    /// Key of the global provider.
    pub struct Key;

    /// The global provider.
    pub struct Store;

    /// Uses the store.
    pub struct Service {
        store: Arc<Store>,
    }

    journal_hooks!(Store => "Store", Service => "Service");

    /// Global module written by hand.
    pub struct StoreModule {
        store: Arc<Store>,
    }

    impl Module for StoreModule {
        type Imports = ();

        /// Creates the store.
        async fn create((): ()) -> Result<Self> {
            record("create Store");
            Ok(Self {
                store: Arc::new(Store),
            })
        }

        /// Registers the five hooks.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module
                .on_module_init(&self.store)
                .on_application_bootstrap(&self.store)
                .on_module_destroy(&self.store)
                .before_application_shutdown(&self.store)
                .on_application_shutdown(&self.store);
        }
    }

    impl pravel::Global<Key> for Store {
        type Module = StoreModule;

        /// Returns the shared store.
        fn export(module: &StoreModule) -> Arc<Self> {
            module.store.clone()
        }
    }

    /// Feature that takes the store without importing its module.
    pub struct Feature {
        pub service: Arc<Service>,
    }

    impl Module for Feature {
        type Imports = ();

        /// Takes the store from the global module.
        async fn create((): ()) -> Result<Self> {
            let store = pravel::global::<Store, _>().await?;
            Ok(Self {
                service: Arc::new(Service { store }),
            })
        }

        /// Registers the five hooks.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module
                .on_module_init(&self.service)
                .on_application_bootstrap(&self.service)
                .on_module_destroy(&self.service)
                .before_application_shutdown(&self.service)
                .on_application_shutdown(&self.service);
        }
    }

    /// Lists the feature before the global module.
    pub struct Root {
        _feature: Arc<Feature>,
        _store: Arc<StoreModule>,
    }

    impl Module for Root {
        type Imports = (Arc<Feature>, Arc<StoreModule>);

        /// Holds the imports, which share one store.
        async fn create((feature, store): Self::Imports) -> Result<Self> {
            assert!(Arc::ptr_eq(&feature.service.store, &store.store));
            Ok(Self {
                _feature: feature,
                _store: store,
            })
        }
    }
}

/// GL2, GL10 without macros: `Global` and `pravel::global` give one instance, started before its user and stopped
/// after it.
#[tokio::test]
async fn gl10_d_by_hand() {
    let app = launch::<by_hand::Root>().await;
    assert_eq!(take_journal(), ["create Store"]);
    assert_eq!(
        hooks(app).await,
        [
            "Store on_module_init",
            "Service on_module_init",
            "Store on_application_bootstrap",
            "Service on_application_bootstrap",
            "Service on_module_destroy",
            "Store on_module_destroy",
            "Service before_application_shutdown",
            "Store before_application_shutdown",
            "Service on_application_shutdown",
            "Store on_application_shutdown",
        ]
    );
}

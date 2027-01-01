//! Lifecycle hooks written as methods in the block of the class (0.3, `docs/design/0.11-hooks-in-class.md`): rules
//! HK1, HK3, HK7 and HK10 on top of L1, L2, L4 and L5 of the `execution-pipeline` skill.
//!
//! The order is checked three times: hooks in the class blocks, one trait implementation per hook, and modules
//! written by hand with `ModuleBuilder`. All three must give one journal.
//!
//! NestJS sources (nestjs/nest, tag v12.8.0, with v12.7.4 compared): `packages/core/nest-application-context.ts`
//! (phases, module order by distance, `init`), `packages/core/hooks/*.ts` (within a module: dependency levels,
//! ascending at start and descending at shutdown, the module class last; an error at start rejects, one at shutdown
//! is logged), `packages/core/hooks/utils/get-instances-grouped-by-hierarchy-level.ts`,
//! `integration/hooks/e2e/{lifecycle-hook-order,shared-instance-hooks,on-module-init,on-app-shutdown}.spec.ts`.
//! Differences on purpose: a hook is `async` and returns a `Result` (HK-X1, HK-X2); within a module pravel runs
//! controllers and then enhancers after all providers, where NestJS sorts all of them by dependency level (L1).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_parity::*;
use tokio::net::TcpListener;

/// What initializes in the module that owns the database, in order.
const DATABASE: [&str; 4] = ["Config", "Pool", "Database", "DatabaseModule"];
/// The same for the module of the cats: provider, controller, enhancer, module.
const CATS: [&str; 4] = ["CatsService", "Cats", "Logging", "CatsModule"];
/// The same for the other import of the root.
const HEALTH: [&str; 2] = ["Health", "HealthModule"];

/// Returns the journal of a whole run: modules farthest first at the start, the reverse at shutdown, and every phase
/// finished for all modules before the next.
fn expected() -> Vec<String> {
    let started = [&DATABASE[..], &CATS, &HEALTH, &["RootModule"]].concat();
    // NestJS would run `Cats` (dependency level 2) before `Logging` (level 1) here.
    let stopped = [
        "RootModule",
        "Health",
        "HealthModule",
        "Logging",
        "Cats",
        "CatsService",
        "CatsModule",
        "Database",
        "Pool",
        "Config",
        "DatabaseModule",
    ];
    let phase = |names: &[&str], hook: &str| {
        let events = names.iter().map(|name| format!("{name} {hook}"));
        events.collect::<Vec<_>>()
    };
    [
        phase(&started, "on_module_init"),
        phase(&started, "on_application_bootstrap"),
        phase(&stopped, "on_module_destroy"),
        phase(&stopped, "before_application_shutdown"),
        phase(&stopped, "on_application_shutdown"),
    ]
    .concat()
}

/// Initializes and closes an application, and returns what its hooks recorded.
async fn run<M: Module>() -> Vec<String> {
    let mut app = launch::<M>().await;
    start_journal();
    app.init().await.unwrap();
    app.close().await.unwrap();
    take_journal()
}

/// Hooks in the block of the class. The dependencies are only there to order the hooks.
#[allow(dead_code)]
mod inside {
    use super::*;

    /// Writes a block of a class with all five hooks after `items`.
    macro_rules! hooked {
        (#[$attribute:meta] $(#[$more:meta])* impl $class:ident as $name:literal { $($items:tt)* }) => {
            #[$attribute]
            $(#[$more])*
            impl $class {
                $($items)*

                /// Records the hook.
                async fn on_module_init() -> Result<()> {
                    record(concat!($name, " on_module_init"));
                    Ok(())
                }

                /// Records the hook.
                async fn on_application_bootstrap() -> Result<()> {
                    record(concat!($name, " on_application_bootstrap"));
                    Ok(())
                }

                /// Records the hook.
                async fn on_module_destroy() -> Result<()> {
                    record(concat!($name, " on_module_destroy"));
                    Ok(())
                }

                /// Records the hook, leaving out the signal (HK3).
                async fn before_application_shutdown() -> Result<()> {
                    record(concat!($name, " before_application_shutdown"));
                    Ok(())
                }

                /// Records the hook, leaving out the signal (HK3).
                async fn on_application_shutdown() -> Result<()> {
                    record(concat!($name, " on_application_shutdown"));
                    Ok(())
                }
            }
        };
    }

    hooked!(#[injectable] impl Config as "Config" {});
    hooked!(#[injectable] impl Pool as "Pool" {});
    hooked!(#[injectable] impl Database as "Database" { fn constructor(pool: Pool); });
    hooked!(#[injectable] impl CatsService as "CatsService" { fn constructor(database: Database); });
    hooked!(#[controller("cats")] #[use_interceptors(Logging)] impl Cats as "Cats" {
        fn constructor(service: CatsService);
    });
    /// Provider of the other module.
    pub struct Health;

    hooked!(#[injectable] impl Health as "Health" {
        /// Creates the class.
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            Self
        }
    });

    /// The hooks of an enhancer are in the block of its trait.
    #[injectable]
    impl Interceptor for Logging {
        fn constructor(database: Database);

        /// Calls the handler.
        async fn intercept(_context: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
            next.handle().await
        }

        /// Records the hook.
        async fn on_module_init() -> Result<()> {
            record("Logging on_module_init");
            Ok(())
        }

        /// Records the hook.
        async fn on_application_bootstrap() -> Result<()> {
            record("Logging on_application_bootstrap");
            Ok(())
        }

        /// Records the hook.
        async fn on_module_destroy() -> Result<()> {
            record("Logging on_module_destroy");
            Ok(())
        }

        /// Records the hook.
        async fn before_application_shutdown() -> Result<()> {
            record("Logging before_application_shutdown");
            Ok(())
        }

        /// Records the hook.
        async fn on_application_shutdown() -> Result<()> {
            record("Logging on_application_shutdown");
            Ok(())
        }
    }

    /// A value and a factory result, whose classes have hooks and no constructor.
    #[module(
        providers = [
            { provide: Config, use_value: Config {} },
            { provide: Pool, use_factory: |_config: Arc<Config>| async { Ok(Pool {}) }, inject: [Config] },
            Database,
        ],
        exports = [Database],
    )]
    struct DatabaseModule;
    hooked!(#[module] impl DatabaseModule as "DatabaseModule" {});

    /// The cats, with a controller and an interceptor.
    #[module(imports = [DatabaseModule], controllers = [Cats], providers = [CatsService])]
    struct CatsModule;
    hooked!(#[module] impl CatsModule as "CatsModule" {});

    /// A module that imports nothing.
    #[module(providers = [Health])]
    struct HealthModule;
    hooked!(#[module] impl HealthModule as "HealthModule" {});

    /// The root.
    #[module(imports = [CatsModule, HealthModule])]
    struct RootModule;
    hooked!(#[module] impl RootModule as "RootModule" {});

    /// HK1, HK7, L1, L2: hooks in the blocks of providers, a value, a factory result, an interceptor, a controller
    /// and the module classes run in the order of the modules, each once.
    #[tokio::test]
    async fn hk7_a_hooks_in_the_class() {
        assert_eq!(run::<RootModule>().await, expected());
    }
}

/// Hooks in one trait implementation each, as before 0.3.
mod separate {
    use super::*;

    /// Value provider.
    pub struct Config;

    /// Result of a factory.
    pub struct Pool;

    /// Depends on the pool.
    #[injectable]
    pub struct Database {
        _pool: Arc<Pool>,
    }

    /// Depends on the database.
    #[injectable]
    pub struct CatsService {
        _database: Arc<Database>,
    }

    /// Interceptor of the controller.
    #[injectable]
    pub struct Logging {
        _database: Arc<Database>,
    }

    impl Interceptor for Logging {
        /// Calls the handler.
        async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
            next.handle().await
        }
    }

    /// Controller.
    #[injectable]
    pub struct Cats {
        _service: Arc<CatsService>,
    }

    #[controller("cats")]
    #[use_interceptors(Logging)]
    impl Cats {}

    /// Provider of the other module.
    #[injectable]
    pub struct Health;

    /// Owns the database.
    #[module(
        providers = [
            { provide: Config, use_value: Config },
            { provide: Pool, use_factory: |_config: Arc<Config>| async { Ok(Pool) }, inject: [Config] },
            Database,
        ],
        exports = [Database],
    )]
    pub struct DatabaseModule;

    /// The cats.
    #[module(imports = [DatabaseModule], controllers = [Cats], providers = [CatsService])]
    pub struct CatsModule;

    /// A module that imports nothing.
    #[module(providers = [Health])]
    pub struct HealthModule;

    /// The root.
    #[module(imports = [CatsModule, HealthModule])]
    pub struct RootModule;

    journal_hooks!(
        Config => "Config",
        Pool => "Pool",
        Database => "Database",
        CatsService => "CatsService",
        Logging => "Logging",
        Cats => "Cats",
        Health => "Health",
        DatabaseModule => "DatabaseModule",
        CatsModule => "CatsModule",
        HealthModule => "HealthModule",
        RootModule => "RootModule",
    );
}

/// The graph with modules written by hand. It registers what the macros register, in the same order.
mod by_hand {
    use super::*;

    /// Instance that only records its hooks.
    struct Named<const N: usize>;

    /// Names of the instances, by the parameter of [`Named`].
    const NAMES: [&str; 7] = [
        "Config",
        "Pool",
        "Database",
        "CatsService",
        "Cats",
        "Logging",
        "Health",
    ];

    journal_hooks!([const N: usize] Named<N> => NAMES.get(N).copied().unwrap_or_default());

    /// Registers the five hooks of one instance.
    fn register<T>(module: &mut ModuleBuilder, instance: &Arc<T>)
    where
        T: OnModuleInit
            + OnApplicationBootstrap
            + OnModuleDestroy
            + BeforeApplicationShutdown
            + OnApplicationShutdown,
    {
        module
            .on_module_init(instance)
            .on_application_bootstrap(instance)
            .on_module_destroy(instance)
            .before_application_shutdown(instance)
            .on_application_shutdown(instance);
    }

    /// Defines a module that registers the listed instances of [`Named`] in order, and itself last.
    macro_rules! module {
        ($module:ident imports $imports:ty; registers [$($number:literal),*]) => {
            /// Module written by hand.
            pub struct $module;

            impl Module for $module {
                type Imports = $imports;

                /// Creates the module.
                async fn create(_: Self::Imports) -> Result<Self> {
                    Ok(Self)
                }

                /// Registers the hooks of the instances, then those of the module.
                fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                    $(register(module, &Arc::new(Named::<$number>));)*
                    register(module, self);
                }
            }

            journal_hooks!($module => stringify!($module));
        };
    }

    module!(DatabaseModule imports (); registers [0, 1, 2]);
    module!(CatsModule imports (Arc<DatabaseModule>,); registers [3, 4, 5]);
    module!(HealthModule imports (); registers [6]);
    module!(RootModule imports (Arc<CatsModule>, Arc<HealthModule>); registers []);
}

/// HK7, HK10: one trait implementation per hook gives the same journal.
#[tokio::test]
async fn hk7_b_separate_implementations() {
    assert_eq!(run::<separate::RootModule>().await, expected());
}

/// HK7: modules written by hand give the same journal, without macros.
#[tokio::test]
async fn hk7_c_modules_by_hand() {
    assert_eq!(run::<by_hand::RootModule>().await, expected());
}

/// Provider whose shutdown hooks record the signal they get.
#[injectable]
impl Signalled {
    /// Records the signal.
    async fn before_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> {
        record(format!("before_application_shutdown {signal:?}"));
        Ok(())
    }

    /// Records the signal.
    async fn on_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> {
        record(format!("on_application_shutdown {signal:?}"));
        Ok(())
    }
}

/// Lists [`Signalled`].
#[module(providers = [Signalled])]
struct SignalledModule;

/// HK3: `close` gives the shutdown hooks no signal. NestJS passes `undefined` to them for `app.close()`; its
/// `close(signal)` with an argument has no counterpart in pravel.
#[tokio::test]
async fn hk3_a_close_gives_no_signal() {
    assert_eq!(
        run::<SignalledModule>().await,
        [
            "before_application_shutdown None",
            "on_application_shutdown None"
        ]
    );
}

/// HK3, L4: a process signal reaches the hooks in the class block that take it.
#[cfg(unix)]
#[tokio::test]
async fn hk3_b_process_signal() {
    use std::{
        io::{BufRead, BufReader, Read},
        process::{Command, Stdio},
    };

    let mut child = Command::new(env!("CARGO_BIN_EXE_signal_app"))
        .arg("class")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut address = String::new();
    output.read_line(&mut address).unwrap();
    // An answer proves that the signal handlers are installed.
    let ping = get_over_tcp(address.trim().parse().unwrap(), "/ping");
    within("child answers", ping).await;
    let kill = Command::new("kill")
        .args(["-s", "TERM", &child.id().to_string()])
        .status();
    assert!(kill.unwrap().success());
    let exit = tokio::task::spawn_blocking(move || {
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        (child.wait().unwrap(), rest)
    });
    let (status, rest) = within("child exits", exit).await.unwrap();

    assert_eq!(status.code(), Some(0), "{status}");
    assert_eq!(
        rest.lines().collect::<Vec<_>>(),
        [
            "on_module_destroy",
            "before_application_shutdown Some(Sigterm)",
            "on_application_shutdown Some(Sigterm)",
        ]
    );
}

/// Declares, for a test of a failing start, a provider of an imported module and the two module classes, each with
/// both start hooks and one shutdown hook. The hook named `FAIL` fails.
macro_rules! failing_app {
    ($fail:literal) => {
        /// Records `event` and fails when it is the one of this application.
        fn step(event: &str) -> Result<()> {
            record(event);
            if event == $fail {
                return Err(InternalServerErrorException::new("no connection").into());
            }
            Ok(())
        }

        /// Provider of the imported module.
        #[injectable]
        impl Connection {
            /// Records the hook.
            async fn on_module_init() -> Result<()> {
                step("Connection on_module_init")
            }

            /// Records the hook.
            async fn on_application_bootstrap() -> Result<()> {
                step("Connection on_application_bootstrap")
            }

            /// Records the hook.
            async fn on_application_shutdown() -> Result<()> {
                step("Connection on_application_shutdown")
            }
        }

        /// The imported module.
        #[module(providers = [Connection])]
        struct ConnectionModule;

        #[module]
        impl ConnectionModule {
            /// Records the hook.
            async fn on_module_init() -> Result<()> {
                step("ConnectionModule on_module_init")
            }

            /// Records the hook.
            async fn on_application_bootstrap() -> Result<()> {
                step("ConnectionModule on_application_bootstrap")
            }
        }

        /// The root.
        #[module(imports = [ConnectionModule])]
        struct RootModule;

        #[module]
        impl RootModule {
            /// Records the hook.
            async fn on_module_init() -> Result<()> {
                step("RootModule on_module_init")
            }

            /// Records the hook.
            async fn on_application_bootstrap() -> Result<()> {
                step("RootModule on_application_bootstrap")
            }
        }
    };
}

/// Initializes an application that fails. Returns the failed hook, the message and the journal.
async fn failed_init<M: Module>() -> (&'static str, String, Vec<String>) {
    let mut app = launch::<M>().await;
    start_journal();
    match app.init().await {
        Err(AppError::Hook { hook, source, .. }) => (hook, source.to_string(), take_journal()),
        other => panic!("expected a failed hook, got {other:?}"),
    }
}

/// L4: an error of `on_module_init` in a provider block stops the start: neither its module class nor any importer
/// runs a hook, and no bootstrap hook runs.
#[tokio::test]
async fn l4_a_provider_init_error() {
    failing_app!("Connection on_module_init");
    let (hook, message, events) = failed_init::<RootModule>().await;
    assert_eq!(
        (hook, message.as_str()),
        ("on_module_init", "no connection")
    );
    assert_eq!(events, ["Connection on_module_init"]);
}

/// L4: an error of `on_module_init` in a `#[module]` block stops before the importer and before every bootstrap hook.
#[tokio::test]
async fn l4_b_module_init_error() {
    failing_app!("ConnectionModule on_module_init");
    let (hook, _, events) = failed_init::<RootModule>().await;
    assert_eq!(hook, "on_module_init");
    assert_eq!(
        events,
        [
            "Connection on_module_init",
            "ConnectionModule on_module_init"
        ]
    );
}

/// L4: an error of `on_application_bootstrap` stops the remaining bootstrap hooks, after every init hook ran.
#[tokio::test]
async fn l4_c_bootstrap_error() {
    failing_app!("Connection on_application_bootstrap");
    let (hook, _, events) = failed_init::<RootModule>().await;
    assert_eq!(hook, "on_application_bootstrap");
    assert_eq!(
        events,
        [
            "Connection on_module_init",
            "ConnectionModule on_module_init",
            "RootModule on_module_init",
            "Connection on_application_bootstrap",
        ]
    );
}

/// L5: `listen` returns the error of an init hook written in a class block and runs the shutdown hooks.
#[tokio::test]
async fn l5_a_listen_with_failing_hook() {
    failing_app!("RootModule on_module_init");
    let app = launch::<RootModule>().await;
    start_journal();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let error = within("listen returns", app.listen(listener))
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            AppError::Hook {
                hook: "on_module_init",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(
        take_journal(),
        [
            "Connection on_module_init",
            "ConnectionModule on_module_init",
            "RootModule on_module_init",
            "Connection on_application_shutdown",
        ]
    );
}

/// HK7: a provider that two modules inject, that is re-exported and that has a second name by `use_existing` gets
/// each hook once. NestJS does the same (`getNonAliasProviders`, `shared-instance-hooks.spec.ts`).
#[tokio::test]
async fn hk7_d_once_per_instance() {
    /// Another name of the shared class.
    trait Named: Send + Sync {}

    /// The shared class.
    #[injectable]
    impl Shared {
        /// Records the hook.
        async fn on_module_init() -> Result<()> {
            record("Shared on_module_init");
            Ok(())
        }

        /// Records the hook.
        async fn on_application_shutdown() -> Result<()> {
            record("Shared on_application_shutdown");
            Ok(())
        }
    }

    impl Named for Shared {}

    /// Owns the class and gives it a second name.
    #[module(
        providers = [Shared, { provide: dyn Named, use_existing: Shared }],
        exports = [Shared, dyn Named],
    )]
    struct SharedModule;

    /// Injects both names and exports the class again.
    #[module(imports = [SharedModule], exports = [Shared])]
    struct FirstModule {
        _shared: Arc<Shared>,
        _named: Arc<dyn Named>,
    }

    /// Imports the class through both modules.
    #[module(imports = [FirstModule, SharedModule])]
    struct OnceModule {
        _named: Arc<dyn Named>,
    }

    assert_eq!(
        run::<OnceModule>().await,
        ["Shared on_module_init", "Shared on_application_shutdown"]
    );
}

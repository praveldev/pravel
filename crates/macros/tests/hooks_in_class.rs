//! Lifecycle hooks in the block of their class.

// Clippy allows `unwrap` in test functions only, and this file has helpers.
#![allow(clippy::unwrap_used)]

use std::{cell::RefCell, marker::PhantomData};

use pravel::prelude::*;

thread_local! {
    /// What the hooks of one test recorded.
    static JOURNAL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Records a hook.
fn note(text: impl Into<String>) -> Result<()> {
    JOURNAL.with_borrow_mut(|journal| journal.push(text.into()));
    Ok(())
}

/// Starts an application, closes it and returns the journal.
async fn run<M: Module>() -> Vec<String> {
    let mut app = Factory::create::<M>().await.unwrap();
    app.init().await.unwrap();
    app.close().await.unwrap();
    JOURNAL.take()
}

/// A dependency.
#[injectable]
pub struct Name;

impl Name {
    /// Returns the name.
    fn get(&self) -> &'static str {
        "class"
    }
}

/// All hooks, in an order that is not theirs.
#[injectable]
impl Together {
    fn constructor(name: Name);

    /// The last one.
    async fn on_application_shutdown() -> Result<()> {
        note(format!("{} shutdown", self.name.get()))
    }

    /// The one before it, which takes the signal.
    async fn before_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> {
        note(format!("{} before {signal:?}", self.name.get()))
    }

    /// The third one.
    async fn on_module_destroy() -> Result<()> {
        note(format!("{} destroy", self.name.get()))
    }

    /// The second one.
    async fn on_application_bootstrap() -> Result<()> {
        note(format!("{} bootstrap", self.name.get()))
    }

    /// The first one, which uses another function and no future of its own.
    async fn on_module_init(&self) -> Result<()> {
        self.connect().await
    }

    /// An ordinary function.
    async fn connect() -> Result<()> {
        note(format!("{} init", self.name.get()))
    }
}

/// HK1, HK3, HK7: all five hooks run once, in the order of NestJS.
#[tokio::test]
async fn all_hooks() {
    /// Provides the class.
    #[module(providers = [Name, Together])]
    struct AppModule;

    assert_eq!(
        run::<AppModule>().await,
        [
            "class init",
            "class bootstrap",
            "class destroy",
            "class before None",
            "class shutdown"
        ]
    );
}

/// A controller.
#[controller("cats")]
impl Cats {
    /// The hook of a controller.
    async fn on_module_init() -> Result<()> {
        note("controller")
    }

    /// A route beside it.
    #[get]
    async fn find() -> u8 {
        1
    }
}

/// An interceptor.
#[injectable]
impl Interceptor for Logging {
    fn constructor(name: Name);

    /// Calls the handler.
    async fn intercept(context: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let _ = context;
        next.handle().await
    }

    /// The hook of an interceptor.
    async fn on_module_init() -> Result<()> {
        note(format!("interceptor {}", self.name.get()))
    }
}

/// Has one hook in this block and one in the next.
#[injectable]
pub struct Split;

#[injectable]
impl Split {
    /// The hook of a further block.
    async fn on_module_init() -> Result<()> {
        note("further block")
    }

    /// Two hooks of one name under opposite conditions.
    #[cfg(any())]
    async fn on_module_destroy() -> Result<()> {
        note("never")
    }

    /// The other one.
    #[cfg(not(any()))]
    async fn on_module_destroy() -> Result<()> {
        note("condition")
    }
}

#[injectable]
impl OnApplicationBootstrap for Split {
    /// The hook of the separate form.
    async fn on_application_bootstrap() -> Result<()> {
        note("separate")
    }

    /// Another hook in its block.
    async fn on_application_shutdown() -> Result<()> {
        note("beside it")
    }
}

/// Declares an empty class.
#[injectable]
impl OnlyHooks {
    /// The only function.
    async fn on_module_init() -> Result<()> {
        note("only hooks")
    }
}

/// The module with all of them.
#[module(controllers = [Cats], providers = [Name, Logging, Split, OnlyHooks])]
pub struct FeatureModule {
    name: Arc<Name>,
}

#[module]
impl FeatureModule {
    /// The hook of a module.
    async fn on_module_init() -> Result<()> {
        note(self.label())
    }

    /// A function that uses the module.
    fn label() -> String {
        format!("module {}", self.name.get())
    }
}

/// Section 4: hooks in every kind of block.
#[tokio::test]
async fn kinds_of_blocks() {
    let mut journal = run::<FeatureModule>().await;
    journal.sort();
    assert_eq!(
        journal,
        [
            "beside it",
            "condition",
            "controller",
            "further block",
            "interceptor class",
            "module class",
            "only hooks",
            "separate",
        ]
    );
}

/// A class that only a factory can create, because of its field.
pub struct Pool {
    size: u8,
}

#[injectable]
impl Pool {
    /// Closes the pool, which `use_factory` has created.
    async fn on_application_shutdown() -> Result<()> {
        note(format!("closed {}", self.size))
    }
}

/// Creates the pool, with the length of the name as its size.
async fn create_pool(name: Arc<Name>) -> Result<Pool> {
    let size = u8::try_from(name.get().len()).unwrap();
    Ok(Pool { size })
}

/// A class that a module takes as a value.
pub struct Settings(u8);

#[injectable]
impl Settings {
    /// Reads nothing of the class.
    async fn on_module_init() -> Result<()> {
        note("settings")
    }

    /// Uses the value.
    fn level() -> u8 {
        self.0
    }
}

#[injectable]
impl OnModuleDestroy for Settings {
    /// The hook of a further block, in the separate form.
    async fn on_module_destroy() -> Result<()> {
        note(format!("level {}", self.level()))
    }
}

/// A class of `use_factory` or `use_value` has its hooks inside too, without `#[injectable]` on the class, and each runs
/// once.
#[tokio::test]
async fn created_by_the_module() {
    /// Creates both.
    #[module(providers = [
        { provide: Pool, use_factory: create_pool, inject: [Name] },
        { provide: Settings, use_value: Settings(7) },
        Name,
    ])]
    struct AppModule;

    assert_eq!(
        run::<AppModule>().await,
        ["settings", "level 7", "closed 5"]
    );
}

/// Says which class a generic hook belongs to.
trait Label: Send + Sync + 'static {
    /// The name.
    const LABEL: &str;
}

impl Label for u8 {
    const LABEL: &str = "u8";
}

impl Label for u16 {
    const LABEL: &str = "u16";
}

#[injectable]
impl<T: Label> Store<T> {
    pub(crate) fn constructor(marker: PhantomData<fn() -> T>);

    /// Names the argument.
    async fn on_module_init() -> Result<()> {
        note(T::LABEL)
    }
}

/// Generic module.
#[module(providers = [Store<T>])]
struct StoreModule<T: Label>;

/// HK8: the hook of a generic class runs for each set of arguments.
#[tokio::test]
async fn generic_class() {
    /// Imports it twice.
    #[module(imports = [StoreModule<u8>, StoreModule<u16>])]
    struct AppModule;

    assert_eq!(run::<AppModule>().await, ["u8", "u16"]);
}

/// HK3, HK9: a hook can be called by hand, and gets the signal.
#[tokio::test]
async fn call_by_hand() {
    let together = Together {
        name: Arc::new(Name),
    };
    let signal = Some(ShutdownSignal::Sigint);
    together.before_application_shutdown(signal).await.unwrap();
    assert_eq!(JOURNAL.take(), ["class before Some(Sigint)"]);
    OnlyHooks {}.on_module_init().await.unwrap();
    assert_eq!(JOURNAL.take(), ["only hooks"]);
}

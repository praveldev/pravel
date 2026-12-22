//! `#[module]`: a test can replace every form of provider, and what is replaced does not run.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::{cell::RefCell, sync::Arc};

use pravel::prelude::*;
use pravel_testing::{Test, TestingModuleBuilder};

thread_local! {
    /// Constructors and hooks in the order they ran in one test.
    static EVENTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Records an event.
fn record(event: &'static str) {
    EVENTS.with_borrow_mut(|events| events.push(event));
}

/// Creates the modules with the overrides and runs their hooks. Returns them with everything that happened.
async fn run<M: Module>(
    builder: TestingModuleBuilder<M>,
) -> (ApplicationContext<M>, Vec<&'static str>) {
    let module = builder.compile().await.unwrap();
    let mut context = module.create_application_context().await.unwrap();
    context.close().await.unwrap();
    (context, EVENTS.take())
}

/// Gives the time.
trait Clock: Send + Sync {
    /// Returns the time.
    fn now(&self) -> u64;
}

/// The same trait under another name, for aliases.
trait Time: Clock {}

/// Implements the traits of this file for a clock, and hooks that record their calls.
macro_rules! clocks {
    ($($ty:ident: $now:literal, $init:literal, $destroy:literal;)+) => {$(
        impl Clock for $ty {
            /// Returns a fixed time.
            fn now(&self) -> u64 {
                $now
            }
        }
        impl Time for $ty {}
        impl OnModuleInit for $ty {
            /// Records the call.
            async fn on_module_init(&self) -> Result<()> {
                record($init);
                Ok(())
            }
        }
        impl OnModuleDestroy for $ty {
            /// Records the call.
            async fn on_module_destroy(&self) -> Result<()> {
                record($destroy);
                Ok(())
            }
        }
    )+};
}

/// Class with a constructor that records its call.
struct SystemClock;

#[injectable]
impl SystemClock {
    /// Records the call and creates the clock.
    fn new() -> Self {
        record("new system");
        Self
    }
}

/// Class that needs another provider.
struct Zoned;

#[injectable]
impl Zoned {
    /// Records the call and creates the clock.
    fn new(_setting: Arc<Setting>) -> Self {
        record("new zoned");
        Self
    }
}

/// Clock made by an expression.
struct Quartz;

clocks!(
    SystemClock: 1, "init system", "destroy system";
    Zoned: 2, "init zoned", "destroy zoned";
    Quartz: 3, "init quartz", "destroy quartz";
    Fake: 4, "init fake", "destroy fake";
);

/// Replacement for every token that is a trait. Its hooks are not found, because the token hides its type.
struct Fake;

/// Setting with a hook.
struct Setting(u8);

impl OnModuleInit for Setting {
    /// Records the call.
    async fn on_module_init(&self) -> Result<()> {
        record("init setting");
        Ok(())
    }
}

/// Records the call and waits. Fails when `text` is not a number.
async fn read_setting(text: &str) -> Result<u8, std::num::ParseIntError> {
    record("read setting");
    tokio::task::yield_now().await;
    text.parse()
}

/// Records the call and creates a clock. Never fails.
fn make_quartz() -> Result<Quartz> {
    record("new quartz");
    Ok(Quartz)
}

/// Result of a factory.
struct Pool(u8);

/// Records the call and creates the pool. Never fails.
async fn connect(setting: Arc<Setting>) -> Result<Pool> {
    record("connect");
    Ok(Pool(setting.0))
}

/// Class behind a trait.
#[module(
    providers = [
        { provide: dyn Clock, use_class: Zoned },
        { provide: Setting, use_value: Setting(1) },
    ],
    exports = [dyn Clock],
)]
struct ClassModule;

/// The class runs with its hooks, once each and dependencies first; replaced, neither the class nor any hook runs.
#[tokio::test]
async fn class_behind_a_trait() {
    let (context, events) = run(Test::create_testing_module::<ClassModule>()).await;
    assert_eq!(context.get::<dyn Clock>().now(), 2);
    let expected = ["new zoned", "init setting", "init zoned", "destroy zoned"];
    assert_eq!(events, expected);

    let builder = Test::create_testing_module::<ClassModule>()
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(Fake));
    let (context, events) = run(builder).await;
    assert_eq!(context.get::<dyn Clock>().now(), 4);
    assert_eq!(events, ["init setting"]);
}

/// The class behind another token is not a token itself.
#[tokio::test]
async fn class_is_not_a_token() {
    let builder = Test::create_testing_module::<ClassModule>()
        .override_provider::<Zoned>()
        .use_value(Arc::new(Zoned));
    let result = builder.compile().await;
    assert!(matches!(result, Err(AppError::Testing(_))));
}

/// Values of every kind.
#[module(
    providers = [
        { provide: Setting, use_value: Setting(read_setting("5").await?) },
        { provide: dyn Clock, use_value: make_quartz()? },
        { provide: dyn Fn(u32) -> u32 + Send + Sync, use_value: |number| number + 1 },
    ],
    exports = [Setting, dyn Clock, dyn Fn(u32) -> u32 + Send + Sync],
)]
struct ValueModule;

/// Values may use `?` and `.await`, and a closure takes its types from the token.
#[tokio::test]
async fn values() {
    let (context, events) = run(Test::create_testing_module::<ValueModule>()).await;
    assert_eq!(context.get::<Setting>().0, 5);
    assert_eq!(context.get::<dyn Clock>().now(), 3);
    assert_eq!(context.get::<dyn Fn(u32) -> u32 + Send + Sync>()(1), 2);
    let expected = [
        "read setting",
        "new quartz",
        "init setting",
        "init quartz",
        "destroy quartz",
    ];
    assert_eq!(events, expected);
}

/// A replaced expression is not evaluated. The hooks of a replacement run when its type is the token.
#[tokio::test]
async fn replaced_values() {
    let builder = Test::create_testing_module::<ValueModule>()
        .override_provider::<Setting>()
        .use_value(Arc::new(Setting(6)))
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(Fake))
        .override_provider::<dyn Fn(u32) -> u32 + Send + Sync>()
        .use_value(Arc::new(|number: u32| number * 10));
    let (context, events) = run(builder).await;
    assert_eq!(context.get::<Setting>().0, 6);
    assert_eq!(context.get::<dyn Clock>().now(), 4);
    assert_eq!(context.get::<dyn Fn(u32) -> u32 + Send + Sync>()(2), 20);
    assert_eq!(events, ["init setting"]);
}

/// An alias before its target, and one that nobody uses.
#[module(
    providers = [
        { provide: dyn Clock, use_existing: SystemClock },
        { provide: dyn Time, use_existing: SystemClock },
        Zoned,
        SystemClock,
        { provide: Setting, use_value: Setting(1) },
    ],
    exports = [dyn Clock, SystemClock],
)]
struct AliasModule;

/// An alias shares the instance of its target, whose hooks run once, and does not change the order of creation.
#[tokio::test]
async fn aliases() {
    let (context, events) = run(Test::create_testing_module::<AliasModule>()).await;
    let clock: Arc<dyn Clock> = context.get::<SystemClock>();
    assert!(Arc::ptr_eq(&clock, &context.get::<dyn Clock>()));
    let expected = [
        "new zoned",
        "new system",
        "init setting",
        "init zoned",
        "init system",
        "destroy system",
        "destroy zoned",
    ];
    assert_eq!(events, expected);
}

/// Replacing an alias leaves its target alone, also when nobody uses the alias.
#[tokio::test]
async fn replaced_aliases() {
    let builder = Test::create_testing_module::<AliasModule>()
        .override_provider::<dyn Clock>()
        .use_value(Arc::new(Fake))
        .override_provider::<dyn Time>()
        .use_value(Arc::new(Fake));
    let (context, events) = run(builder).await;
    assert_eq!(context.get::<dyn Clock>().now(), 4);
    assert_eq!(context.get::<SystemClock>().now(), 1);
    assert!(events.contains(&"new system") && events.contains(&"init system"));
}

/// Replacing the target changes what the alias gives.
#[tokio::test]
async fn replaced_target_of_an_alias() {
    let builder = Test::create_testing_module::<AliasModule>()
        .override_provider::<SystemClock>()
        .use_value(Arc::new(SystemClock));
    let (context, events) = run(builder).await;
    let clock: Arc<dyn Clock> = context.get::<SystemClock>();
    assert!(Arc::ptr_eq(&clock, &context.get::<dyn Clock>()));
    assert!(!events.contains(&"new system"));
}

/// The forms that already had a cell of their token.
#[module(
    providers = [
        SystemClock,
        { provide: Pool, use_factory: connect, inject: [Setting] },
        { provide: Setting, use_value: Setting(1) },
    ],
    exports = [SystemClock, Pool],
)]
struct PlainModule;

/// A replaced class and a replaced factory do not run.
#[tokio::test]
async fn replaced_class_and_factory() {
    let (context, events) = run(Test::create_testing_module::<PlainModule>()).await;
    assert_eq!(context.get::<Pool>().0, 1);
    assert!(events.contains(&"new system") && events.contains(&"connect"));

    let builder = Test::create_testing_module::<PlainModule>()
        .override_provider::<SystemClock>()
        .use_value(Arc::new(SystemClock))
        .override_provider::<Pool>()
        .use_value(Arc::new(Pool(8)));
    let (context, events) = run(builder).await;
    assert_eq!(context.get::<Pool>().0, 8);
    assert_eq!(events, ["init setting", "init system", "destroy system"]);
}

/// The same type spelled in two ways.
#[module(
    providers = [{ provide: SystemClock, use_class: self::SystemClock }],
    exports = [SystemClock],
)]
struct RenamedModule;

/// The hooks of a class run once, for the original and for a replacement, however the type is spelled.
#[tokio::test]
async fn class_spelled_in_two_ways() {
    let builder = Test::create_testing_module::<RenamedModule>();
    let (_, events) = run(builder).await;
    assert_eq!(events, ["new system", "init system", "destroy system"]);

    let replacement = Arc::new(SystemClock);
    let builder = Test::create_testing_module::<RenamedModule>()
        .override_provider::<SystemClock>()
        .use_value(replacement.clone());
    let (context, events) = run(builder).await;
    assert!(Arc::ptr_eq(&replacement, &context.get::<SystemClock>()));
    assert_eq!(events, ["init system", "destroy system"]);
}

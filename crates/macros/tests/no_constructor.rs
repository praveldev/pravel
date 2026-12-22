//! EC: classes without dependencies whose block has no `constructor`, compiled and run.

#![deny(warnings, missing_docs, unreachable_pub, unused_qualifications)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

#[allow(unreachable_pub)]
mod common;

use std::sync::atomic::{AtomicBool, Ordering};

use common::{get, service};
use pravel::prelude::*;

use files::Dogs;

/// EC1: lets in who asks nicely.
#[injectable]
impl CanActivate for PoliteGuard {
    async fn can_activate(ctx: &ExecutionContext) -> Result<bool> {
        let request = ctx.switch_to_http()?.get_request();
        Ok(request.uri().query() != Some("rude"))
    }
}

/// Tells whether the hook of the guard ran.
static IS_READY: AtomicBool = AtomicBool::new(false);

/// EC-R3: the hook of a class that the block above declares.
#[injectable]
impl OnModuleInit for PoliteGuard {
    async fn on_module_init() -> Result<()> {
        IS_READY.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// EC1: a service without anything but functions.
#[injectable]
impl Greeter {
    /// Greets.
    pub fn greet(name: &str) -> String {
        format!("hello {name}")
    }

    /// Greets the world.
    pub fn world() -> String {
        self.polite(Self::greet("world"))
    }

    /// Adds a word.
    fn polite(&self, text: String) -> String {
        format!("{text}, please")
    }
}

/// EC1: a controller without anything.
#[controller("nothing")]
impl NothingController {}

/// EC1: a controller with routes only.
#[controller("plain")]
#[use_guards(PoliteGuard)]
impl PlainController {
    /// Greets.
    #[get(":name")]
    pub fn greet(name: String) -> String {
        Greeter::greet(&name)
    }
}

/// Depends on a class that has no constructor.
#[controller("world")]
impl WorldController {
    fn constructor(greeter: Greeter);

    /// Greets.
    #[get]
    fn greet() -> String {
        self.greeter.world()
    }
}

/// EC2: a private struct with a field, and no block that reads it.
#[injectable]
struct Counter {
    greeter: Arc<Greeter>,
}

#[injectable]
impl Counter {
    /// Calls another function.
    fn count() -> usize {
        self.text().len()
    }
}

impl Counter {
    /// Reads the field.
    fn text(&self) -> String {
        self.greeter.world()
    }
}

/// EC2: a private unit struct and a private tuple struct, which are also values.
#[injectable]
struct Unit;

#[injectable]
impl Unit {
    /// Returns a number.
    fn one() -> usize {
        let Self = self;
        1
    }
}

/// EC2: one trait twice on one struct.
#[injectable]
impl PipeTransform<i64> for Unit {
    type Output = i64;

    async fn transform(value: i64, _metadata: &ArgumentMetadata) -> Result<i64> {
        Ok(value + 1)
    }
}

#[injectable]
impl PipeTransform<String> for Unit {
    type Output = String;

    async fn transform(value: String, _metadata: &ArgumentMetadata) -> Result<String> {
        Ok(value)
    }
}

/// EC2: blocks without functions, which differ in a constant or in the arguments of a macro.
#[injectable]
impl Unit {
    const TENS: usize = 1;
}

#[injectable]
impl Unit {
    const HUNDREDS: usize = 2;
}

/// Writes a constant.
macro_rules! constant {
    ($name:ident) => {
        const $name: usize = 3;
    };
}

#[injectable]
impl Unit {
    constant!(THREE);
}

#[injectable]
impl Unit {
    constant!(OTHER);
}

/// EC-R2: is empty. A closure returns `Self`, and [`Unit`] is a link.
#[injectable]
impl Built {
    /// Creates one.
    fn build() -> bool {
        let make = || -> Self { Built {} };
        size_of_val(&make()) == 0
    }
}

/// EC2: a struct with a controller block that has only calls.
#[injectable]
struct CountController {
    counter: Arc<Counter>,
    unit: Arc<Unit>,
}

#[controller("count")]
impl CountController {
    /// Adds the numbers.
    #[get(":n")]
    fn count(#[param("n", ParseIntPipe, Unit)] n: i64) -> String {
        format!("{}", self.sum() + usize::try_from(n).unwrap())
    }
}

impl CountController {
    /// Adds the numbers of the dependencies.
    fn sum(&self) -> usize {
        self.counter.count() + self.unit.one()
    }
}

/// Classes in files of their own, exported as `mod.rs` does.
mod files {
    mod dogs {
        use pravel::prelude::*;

        /// EC2: an empty class.
        #[injectable]
        impl Dogs {
            /// Barks.
            pub fn bark() -> &'static str {
                "woof"
            }
        }
    }

    mod more {
        use pravel::prelude::*;

        use super::Dogs;

        /// EC2: a class that is imported by name.
        #[injectable]
        impl Dogs {
            /// Barks twice.
            pub fn bark_twice() -> String {
                let bark = self.name();
                format!("{bark} {bark}")
            }

            /// Returns the text.
            fn name(&self) -> &'static str {
                Self::bark()
            }
        }
    }

    #[allow(unreachable_pub)]
    pub use dogs::Dogs;
}

/// EC3: one of two classes is compiled.
#[cfg(not(test))]
#[controller("conditional")]
impl Conditional {
    /// Is never compiled.
    #[get]
    fn get() -> Missing {}
}

/// EC3: the other one.
#[cfg(test)]
#[controller("conditional")]
impl Conditional {
    fn constructor(dogs: Dogs);

    /// Barks.
    #[get]
    fn get() -> String {
        self.dogs.bark_twice()
    }
}

/// EC3: a class under a condition.
#[cfg(test)]
#[controller("tested")]
impl Tested {
    /// Answers.
    #[get]
    fn get() -> &'static str {
        "tested"
    }
}

/// Lists everything.
#[module(
    controllers = [
        NothingController,
        PlainController,
        WorldController,
        CountController,
        Conditional,
        Tested,
    ],
    providers = [PoliteGuard, Greeter, Counter, Unit, Dogs],
)]
struct AppModule;

/// EC1, EC2: every class is created, and answers with its own functions.
#[tokio::test]
async fn classes_run() {
    let service = service::<AppModule>().await;
    assert!(IS_READY.load(Ordering::SeqCst));
    for (path, expected) in [
        ("/plain/Tom", "hello Tom"),
        ("/world", "hello world, please"),
        ("/count/1", "22"),
        ("/conditional", "woof woof"),
        ("/tested", "tested"),
    ] {
        assert_eq!(
            get(&service, path).await,
            (StatusCode::OK, expected.to_owned())
        );
    }
    assert_eq!(
        get(&service, "/plain/Tom?rude").await.0,
        StatusCode::FORBIDDEN
    );
}

/// EC-R4: the class is written with braces where a value is needed. EC1: a class in the body of a function.
#[tokio::test]
async fn values_and_local_classes() {
    /// Is known in this function only.
    #[injectable]
    impl Local {
        /// Returns a number.
        fn two() -> u8 {
            2
        }
    }
    let _ = PoliteGuard {};
    assert!(Built::build());
    let sum = Unit::TENS + Unit::HUNDREDS + Unit::THREE + Unit::OTHER;
    assert_eq!(sum, 9);
    let _ = Local {};
    assert_eq!(Local::two(), 2);
}

/// Is hidden by the classes of the function below, which say so.
#[allow(dead_code)]
struct Shadowed;

/// EC-X7: nothing is reported for a class and its block in one body, or for a
/// block with a constructor, whatever the names of the module are.
#[test]
fn blocks_in_bodies() {
    /// Is known in this function only.
    #[injectable]
    struct Unit;

    #[injectable]
    impl Unit {
        /// Returns a number.
        fn two() -> usize {
            2
        }
    }

    #[injectable]
    impl Shadowed {
        fn constructor();

        /// Returns a number.
        fn three() -> usize {
            3
        }
    }

    assert_eq!(Unit::two() + Shadowed::three(), 5);
}

/// EC-R7: the names that the checks use are free for classes and for other items of the module.
mod taken_names {
    #![forbid(dead_code)]

    use pravel::prelude::*;

    /// Is generic, so a mention without its argument is an error.
    pub(super) struct Class<T>(pub(super) T);

    /// Is an empty class.
    #[injectable]
    impl Nothing {
        /// Returns a number.
        pub(super) fn one() -> usize {
            1
        }
    }

    /// Is a trait.
    pub(super) trait Enclosing {
        /// Returns a number.
        fn two(&self) -> usize;
    }

    /// Implements the trait.
    #[injectable]
    impl Enclosing for Implementor {
        fn two() -> usize {
            let _ = self;
            2
        }
    }

    /// Classes with the other names.
    pub(super) mod classes {
        use pravel::prelude::*;

        /// Is an empty class.
        #[injectable]
        impl Class {
            /// Returns a number.
            pub(in super::super) fn three() -> usize {
                3
            }
        }

        /// Is an empty class.
        #[injectable]
        impl Enclosing {
            /// Returns a number.
            pub(in super::super) fn four() -> usize {
                4
            }
        }
    }
}

/// EC-R7: the classes of `taken_names` are the ones that the blocks declare, also where `dead_code` is forbidden.
#[test]
fn names_of_the_checks_are_free() {
    use taken_names::{Class, Enclosing, Implementor, Nothing, classes};
    let first = Class(Nothing::one()).0 + Implementor {}.two();
    assert_eq!(
        first + classes::Class::three() + classes::Enclosing::four(),
        10
    );
}

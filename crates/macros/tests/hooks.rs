//! Lifecycle hooks of instances that the macros see only as a trait or as an expression, and the known limits.

mod common;

use std::{cell::RefCell, marker::PhantomData, sync::Arc};

use pravel::prelude::*;

thread_local! {
    /// Names of the types whose hook ran in one test.
    static CALLS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Initializes an application and returns the names of the types whose hook ran.
async fn run<M: Module>() -> Vec<&'static str> {
    let _service = common::service::<M>().await;
    CALLS.take()
}

/// Implements every trait of this file for a type, and a hook that records its name.
macro_rules! hooked {
    ($($ty:ident),+) => {$(
        impl OnModuleInit for $ty {
            /// Records the name of the type.
            async fn on_module_init(&self) -> Result<()> {
                CALLS.with_borrow_mut(|calls| calls.push(stringify!($ty)));
                Ok(())
            }
        }
        impl Clock for $ty {}
        impl CanActivate for $ty {
            /// Allows every call.
            async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
                Ok(true)
            }
        }
    )+};
}

/// Trait without methods.
trait Clock: Send + Sync {}

/// Value with a field, so that it is not a class path.
struct Fixed(#[allow(dead_code)] u8);

/// Class without fields.
#[injectable]
struct Quartz;

hooked!(Fixed, Quartz);

/// H2: the hook of a value is found although its token is a trait. The expression is evaluated in the scope of the
/// module, and closures keep the types that their token gives them.
#[tokio::test]
async fn value_behind_a_trait() {
    /// Provides a value and a closure as traits.
    #[module(providers = [
        { provide: dyn Clock, use_value: Fixed("7".parse::<u8>()?) },
        { provide: dyn Fn(&str) -> usize + Send + Sync, use_value: |text| text.len() },
    ])]
    struct ValueModule {
        clock: Arc<dyn Clock>,
        length: Arc<dyn Fn(&str) -> usize + Send + Sync>,
    }

    assert_eq!(run::<ValueModule>().await, ["Fixed"]);
    let module = ValueModule::create(()).await.unwrap();
    assert_eq!((module.length)("cat"), 3);
    drop(module.clock);
}

/// H2: the hook of a global component given as a value runs once, in the order of the list.
#[tokio::test]
async fn value_as_a_global_component() {
    /// Has two global guards.
    #[module(providers = [
        { provide: APP_GUARD, use_value: Fixed(1) },
        { provide: pravel::APP_GUARD, use_class: Quartz },
    ])]
    struct GuardModule;

    assert_eq!(run::<GuardModule>().await, ["Fixed", "Quartz"]);
}

/// Known limit: a factory that returns a trait hides the type of its result, so its hook does not run.
#[tokio::test]
async fn factory_behind_a_trait() {
    /// Provides the result of a factory as a trait.
    #[module(providers = [{
        provide: dyn Clock,
        use_factory: || async { Ok(Arc::new(Quartz) as Arc<dyn Clock>) },
    }])]
    struct FactoryModule;

    assert!(run::<FactoryModule>().await.is_empty());
}

/// Known limit, as in NestJS: an instance in `#[use_guards]` belongs to no module, so its hook does not run.
#[tokio::test]
async fn instance_on_a_controller() {
    /// Has a guard given as an instance and one given as a class.
    #[injectable]
    struct Home;

    #[controller]
    #[use_guards(Fixed(1), Quartz)]
    impl Home {}

    /// Lists the controller.
    #[module(controllers = [Home])]
    struct HomeModule;

    assert_eq!(run::<HomeModule>().await, ["Quartz"]);
}

/// Guard with a type parameter.
struct Throttle<T>(PhantomData<T>);

#[injectable]
impl<T: Send + Sync + 'static> Throttle<T> {
    /// Creates the guard.
    fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: Send + Sync + 'static> CanActivate for Throttle<T> {
    /// Allows every call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

impl<T: Clone + Send + Sync + 'static> OnModuleInit for Throttle<T> {
    /// Records the name of the type.
    async fn on_module_init(&self) -> Result<()> {
        CALLS.with_borrow_mut(|calls| calls.push("Throttle"));
        Ok(())
    }
}

/// Known limit: the hook needs `T: Clone`, which the generic controller does not state, so it does not run even for
/// a type that is `Clone`. A controller that names the type finds it.
#[tokio::test]
async fn hook_with_a_bound_the_controller_lacks() {
    /// Generic controller.
    struct Crud<T>(PhantomData<T>);

    #[controller]
    #[use_guards(Throttle<T>)]
    impl<T: Send + Sync + 'static> Crud<T> {
        /// Creates the controller.
        fn new() -> Self {
            Self(PhantomData)
        }
    }

    /// Controller that names the type.
    #[injectable]
    struct Plain;

    #[controller]
    #[use_guards(Throttle<u8>)]
    impl Plain {}

    /// Lists the generic controller.
    #[module(controllers = [Crud<u8>])]
    struct GenericModule;

    /// Lists the plain controller.
    #[module(controllers = [Plain])]
    struct PlainModule;

    assert!(run::<GenericModule>().await.is_empty());
    assert_eq!(run::<PlainModule>().await, ["Throttle"]);
}

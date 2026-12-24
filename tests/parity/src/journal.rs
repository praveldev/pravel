//! Events of an application whose classes are created by the macros.
//!
//! Such classes receive only providers, so they cannot be handed a [`Log`](crate::Log). They record in a list that
//! belongs to the thread. Every `#[tokio::test]` runs its whole application on its own thread.

use std::cell::RefCell;

use axum::Router;
use pravel::prelude::*;

thread_local! {
    /// Events of the current test.
    static JOURNAL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Appends an event to the journal of the current test.
pub fn record(event: impl Into<String>) {
    JOURNAL.with_borrow_mut(|journal| journal.push(event.into()));
}

/// Returns the events recorded so far and empties the journal.
pub fn take_journal() -> Vec<String> {
    JOURNAL.take()
}

/// Empties the journal. With `--test-threads=1` several tests share one thread.
pub fn start_journal() {
    JOURNAL.take();
}

/// Creates an application without initializing it. The journal holds the events of its creation.
pub async fn launch<M: Module>() -> App<M, AxumAdapter> {
    start_journal();
    Factory::create::<M>().await.unwrap()
}

/// Creates and initializes an application, and returns its request service with an empty journal.
pub async fn serve<M: Module>() -> Router {
    let router = crate::start(&mut launch::<M>().await).await;
    start_journal();
    router
}

/// Returns the module name and the message of a failed creation of `M`, and panics when it succeeds.
/// The journal holds the events until the failure.
pub async fn launch_error<M: Module>() -> (&'static str, String) {
    start_journal();
    match Factory::create::<M>().await.err() {
        Some(AppError::Module { module, source, .. }) => (module, source.to_string()),
        other => panic!("expected a module error, got {other:?}"),
    }
}

/// Guard, interceptor, pipe and catch-all filter that records its kind and its name, such as `guard C1`.
/// Every name is a class of its own, so that the macros create it.
#[derive(Clone, Copy)]
pub struct Step<const LEVEL: char, const N: u8>;

#[injectable]
impl<const LEVEL: char, const N: u8> Step<LEVEL, N> {
    /// Creates the class.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self
    }
}

impl<const LEVEL: char, const N: u8> CanActivate for Step<LEVEL, N> {
    /// Records `guard <name>` and allows the request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("guard {LEVEL}{N}"));
        Ok(true)
    }
}

impl<const LEVEL: char, const N: u8> Interceptor for Step<LEVEL, N> {
    /// Records `before <name>` and `after <name>` around the inner steps. Fails when they fail.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        record(format!("before {LEVEL}{N}"));
        let reply = next.handle().await;
        record(format!("after {LEVEL}{N}"));
        reply
    }
}

impl<const LEVEL: char, const N: u8> PipeTransform for Step<LEVEL, N> {
    type Output = Value;

    /// Records `pipe <name> <kind>(<argument>)` and returns the value unchanged.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
        let argument = metadata.data.as_deref().unwrap_or_default();
        record(format!("pipe {LEVEL}{N} {:?}({argument})", metadata.kind));
        Ok(value)
    }
}

impl<const LEVEL: char, const N: u8> ExceptionFilter for Step<LEVEL, N> {
    type Exception = Exception;

    /// Records `filter <name>` and answers with it, without a status.
    async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
        record(format!("filter {LEVEL}{N}"));
        Ok(Reply::data(format!("filter {LEVEL}{N}")))
    }
}

/// Implements the five lifecycle hooks for classes by recording `<name> <hook>`.
///
/// `journal_hooks!(Database => "Database", Service => "Service")`, or, for one generic class,
/// `journal_hooks!([T: Bound] Repository<T> => "Repository")`.
#[macro_export]
macro_rules! journal_hooks {
    ([$($generics:tt)*] $class:ty => $name:expr) => {
        impl<$($generics)*> ::pravel::OnModuleInit for $class {
            /// Records the hook. Never fails.
            async fn on_module_init(&self) -> ::pravel::Result<()> {
                $crate::record(format!("{} on_module_init", $name));
                Ok(())
            }
        }
        impl<$($generics)*> ::pravel::OnApplicationBootstrap for $class {
            /// Records the hook. Never fails.
            async fn on_application_bootstrap(&self) -> ::pravel::Result<()> {
                $crate::record(format!("{} on_application_bootstrap", $name));
                Ok(())
            }
        }
        impl<$($generics)*> ::pravel::OnModuleDestroy for $class {
            /// Records the hook. Never fails.
            async fn on_module_destroy(&self) -> ::pravel::Result<()> {
                $crate::record(format!("{} on_module_destroy", $name));
                Ok(())
            }
        }
        impl<$($generics)*> ::pravel::BeforeApplicationShutdown for $class {
            /// Records the hook. Never fails.
            async fn before_application_shutdown(
                &self,
                _: Option<::pravel::ShutdownSignal>,
            ) -> ::pravel::Result<()> {
                $crate::record(format!("{} before_application_shutdown", $name));
                Ok(())
            }
        }
        impl<$($generics)*> ::pravel::OnApplicationShutdown for $class {
            /// Records the hook. Never fails.
            async fn on_application_shutdown(
                &self,
                _: Option<::pravel::ShutdownSignal>,
            ) -> ::pravel::Result<()> {
                $crate::record(format!("{} on_application_shutdown", $name));
                Ok(())
            }
        }
    };
    ($($class:ty => $name:expr),+ $(,)?) => {
        $($crate::journal_hooks!([] $class => $name);)+
    };
}

//! Captures what the framework logs on the current thread.
//!
//! One subscriber is installed for the whole process, and it writes into the log of the current thread, if a test
//! asked for one. A subscriber for each test would lose events: `tracing` caches whether a call site is enabled, and
//! a call site first reached by a thread without a subscriber stays disabled for the scoped subscribers that follow.
//! `crates/microservices/src/test_log.rs` works the same way.

use std::{cell::RefCell, fmt, sync::Once};

use tracing::{
    Event, Metadata, Subscriber,
    field::{Field, Visit},
    span,
};

use crate::Log;

thread_local! {
    /// Where the events of the current thread go, while a test records them.
    static SINK: RefCell<Option<Log>> = const { RefCell::new(None) };
}

/// Makes the subscriber the global one, once.
static INSTALLED: Once = Once::new();

/// Records the events of pravel as `<level> <message>` in a [`Log`].
///
/// It listens on the thread that installed it. Tests that use it run on a current-thread runtime, so the tasks of
/// the application log on the same thread.
pub struct Recorder {
    /// The sink that was active before, restored on drop.
    previous: Option<Log>,
}

impl Recorder {
    /// Starts recording into `log` on this thread, until the returned value is dropped.
    pub fn install(log: &Log) -> Self {
        INSTALLED.call_once(|| {
            // Fails only when another global subscriber exists, and then this file has nothing to record with.
            let _ = tracing::subscriber::set_global_default(Router);
        });
        let previous = SINK.with_borrow_mut(|sink| sink.replace(log.clone()));
        Self { previous }
    }
}

impl Drop for Recorder {
    /// Stops recording on this thread.
    fn drop(&mut self) {
        SINK.with_borrow_mut(|sink| *sink = self.previous.take());
    }
}

/// The global subscriber: hands every event of pravel to the sink of its thread.
struct Router;

impl Subscriber for Router {
    /// Accepts what pravel logs and ignores its dependencies.
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("pravel")
    }

    /// Gives every span the same ID, because spans are not recorded.
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    /// Ignores span fields.
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    /// Ignores relations between spans.
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    /// Records the level and the message.
    fn event(&self, event: &Event<'_>) {
        SINK.with_borrow(|sink| {
            let Some(log) = sink else {
                return;
            };
            let mut message = Message(String::new());
            event.record(&mut message);
            let level = event.metadata().level();
            log.push(format!("{level} {}", message.0));
        });
    }

    /// Ignores entering a span.
    fn enter(&self, _: &span::Id) {}

    /// Ignores leaving a span.
    fn exit(&self, _: &span::Id) {}
}

/// Text of an event.
struct Message(String);

impl Visit for Message {
    /// Keeps the field named `message`.
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

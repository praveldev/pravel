//! `pravel-event-emitter` against `@nestjs/event-emitter`.
//!
//! The package is not installed and nothing was recorded. `@OnEvent` has `suppressErrors: true` by default, so an
//! error of a listener is logged and does not reach the emitter (`docs.nestjs.com/techniques/events`, as given in
//! the spec 0.7, section 3).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pravel::prelude::*;
use pravel_event_emitter::{EventEmitter, EventEmitterModule, on_event};
use pravel_parity::*;

/// An event.
#[derive(Clone)]
struct Created;

/// Two listeners: one fails, one does not.
#[injectable]
impl Listeners {
    /// Fails.
    #[on_event("order.created")]
    fn broken(_event: Created) -> Result<()> {
        record("broken");
        Err(InternalServerErrorException::new("broken").into())
    }

    /// Records the call.
    #[on_event("order.*")]
    fn audit(_event: Created) {
        record("audit");
    }
}

/// Emits from a route.
#[controller("orders")]
impl Orders {
    /// Takes the emitter.
    fn constructor(events: EventEmitter);

    /// Emits without waiting.
    #[post("fire")]
    fn fire() -> String {
        let heard = self.events.emit("order.created", Created);
        record("emit returned");
        heard.to_string()
    }

    /// Emits and waits.
    #[post("wait")]
    async fn wait() -> String {
        let heard = self.events.emit_async("order.created", Created).await;
        record("emit_async returned");
        heard.to_string()
    }
}

/// The application.
#[module(imports = [EventEmitterModule], controllers = [Orders], providers = [Listeners])]
struct AppModule;

/// EV-2 and EV-3: the publisher that waits sees no error, every listener has run, and the request succeeds.
#[tokio::test]
async fn a_failing_listener_does_not_reach_the_publisher() {
    let router = serve::<AppModule>().await;
    let answer = call("POST", "/orders/wait").send(&router).await;
    assert_eq!(answer.plain(), (201, "true"));
    let mut steps = take_journal();
    assert_eq!(steps.pop().as_deref(), Some("emit_async returned"));
    steps.sort();
    assert_eq!(steps, ["audit", "broken"]);
}

/// EV-1: `emit` returns before any listener runs. A documented deviation: NestJS runs the synchronous part of each
/// listener inside `emit`.
#[tokio::test]
async fn emit_returns_before_the_listeners() {
    let router = serve::<AppModule>().await;
    let answer = call("POST", "/orders/fire").send(&router).await;
    assert_eq!(answer.plain(), (201, "true"));
    tokio::task::yield_now().await;
    let steps = take_journal();
    assert_eq!(steps.first().map(String::as_str), Some("emit returned"));
    assert_eq!(steps.len(), 3);
}

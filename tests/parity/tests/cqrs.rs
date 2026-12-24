//! `pravel-cqrs` against `@nestjs/cqrs`.
//!
//! The package is not installed and nothing was recorded. Read on unpkg, `@nestjs/cqrs@11.0.3/dist/event-bus.js`:
//! an error of an event handler is caught and published to `UnhandledExceptionBus`; `registerSaga` runs the commands
//! of a saga through `mergeMap`, which does not wait for one before it starts the next.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pravel::prelude::*;
use pravel_cqrs::{
    Command, CommandBus, CqrsModule, Event, EventBus, command_handler, events_handler, saga,
};
use pravel_parity::*;

/// An order was placed.
#[derive(Clone)]
pub struct Placed;
impl Event for Placed {}

/// One step that a saga asks for.
pub struct Step(&'static str);
impl Command for Step {
    type Output = ();
}

/// Runs the steps.
#[injectable]
impl Steps {
    /// Records the step. `first` waits a few turns, so that an overlap would show. `bad` fails.
    #[command_handler]
    async fn run(step: Step) -> Result<()> {
        record(format!("start {}", step.0));
        if step.0 == "first" {
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }
        record(format!("end {}", step.0));
        if step.0 == "bad" {
            return Err(BadRequestException::new("bad").into());
        }
        Ok(())
    }
}

/// The saga and a failing handler of the same event.
#[injectable]
impl Sagas {
    /// Asks for three steps.
    #[saga]
    fn placed(_event: Placed) -> Vec<Step> {
        vec![Step("bad"), Step("first"), Step("second")]
    }

    /// Fails.
    #[events_handler]
    fn broken(_event: Placed) -> Result<()> {
        Err(InternalServerErrorException::new("broken").into())
    }
}

/// Publishes from a route.
#[controller("orders")]
impl Orders {
    /// Takes the buses. The command bus makes `init` check the handler.
    fn constructor(events: EventBus, commands: CommandBus<Step>);

    /// Publishes and waits.
    #[post]
    async fn create() -> String {
        let _ = &self.commands;
        let heard = self.events.publish_async(Placed).await;
        record("published");
        heard.to_string()
    }

    /// Runs one failing command.
    #[post("bad")]
    async fn bad() -> Result<()> {
        self.commands.execute(Step("bad")).await
    }
}

/// The application.
#[module(imports = [CqrsModule], controllers = [Orders], providers = [Steps, Sagas])]
struct AppModule;

/// CQ-2: the error of a command handler reaches the caller, so an `HttpException` keeps its status.
#[tokio::test]
async fn the_error_of_a_command_reaches_the_caller() {
    let router = serve::<AppModule>().await;
    let answer = call("POST", "/orders/bad").send(&router).await;
    assert_eq!(answer.status.as_u16(), 400);
}

/// CQ-8 and CQ-9: the publisher sees neither a failing event handler nor a failing command of a saga. The commands
/// run one after the other, after a failed one too. NestJS starts them together (`mergeMap`): the spec states this
/// order in CQ-9 without naming the difference.
#[tokio::test]
async fn saga_commands_run_in_order_and_failures_stay_inside() {
    let router = serve::<AppModule>().await;
    let answer = call("POST", "/orders").send(&router).await;
    assert_eq!(answer.plain(), (201, "true"));
    assert_eq!(
        take_journal(),
        [
            "start bad",
            "end bad",
            "start first",
            "end first",
            "start second",
            "end second",
            "published",
        ]
    );
}

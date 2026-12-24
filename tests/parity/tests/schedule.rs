//! `pravel-schedule` against `@nestjs/schedule`.
//!
//! The package is not installed and nothing was recorded: the expected start and stop of jobs are those of section
//! 2.1 of `docs/design/0.7-schedule-terminus.md` (jobs start in `onApplicationBootstrap`, stop in
//! `beforeApplicationShutdown`, a failing job is logged and goes on). Time is a `MockClock`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use pravel::{OnApplicationBootstrap, OnApplicationShutdown, ShutdownSignal, prelude::*};
use pravel_parity::*;
use pravel_schedule::{MockClock, ScheduleClock, ScheduleModule, SchedulerRegistry, interval};
use pravel_testing::Test;

/// A provider with an interval job that fails, and hooks that record.
#[injectable]
impl Tasks {
    /// Records the run and fails.
    #[interval(10)]
    fn tick() -> Result<()> {
        record("job");
        Err(InternalServerErrorException::new("broken").into())
    }
}

impl OnApplicationBootstrap for Tasks {
    /// Records the hook.
    async fn on_application_bootstrap(&self) -> Result<()> {
        record("bootstrap");
        Ok(())
    }
}

impl OnApplicationShutdown for Tasks {
    /// Records the hook.
    async fn on_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
        record("shutdown");
        Ok(())
    }
}

/// The application.
#[module(imports = [ScheduleModule], providers = [Tasks])]
struct AppModule;

/// SC-R6, SC-R13, SC-R18: nothing runs before the application serves; then the job runs once each period, after an
/// error too; after the shutdown it does not run.
#[tokio::test]
async fn jobs_run_between_start_and_shutdown() {
    start_journal();
    let clock = MockClock::new(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000));
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<dyn ScheduleClock>()
        .use_value(Arc::new(clock.clone()))
        .compile()
        .await
        .unwrap();
    let registry = module.get::<SchedulerRegistry>().unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    assert_eq!(take_journal(), ["bootstrap"]);

    let stop = app.shutdown_handle();
    let serving = tokio::spawn(app.serve_connected());
    for _ in 0..2 {
        clock.advance(Duration::from_millis(10)).await.unwrap();
        registry.wait_for_idle().await;
    }
    assert_eq!(take_journal(), ["job", "job"]);

    stop.shutdown();
    within("shutdown", serving).await.unwrap().unwrap();
    // Without jobs nothing may be waiting on the clock, so the result does not matter.
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        clock.advance(Duration::from_secs(1)),
    )
    .await;
    tokio::task::yield_now().await;
    assert_eq!(take_journal(), ["shutdown"]);
}

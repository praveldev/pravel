//! `GET /health`, in the shape of `@nestjs/terminus`.

use std::time::Duration;

use pravel::prelude::*;
use pravel_terminus::{
    DiskHealthIndicator, HealthCheckAttempt, HealthCheckError, HealthCheckResult,
    HealthCheckService, MemoryHealthIndicator, health_check,
};

/// Serves `/health`.
#[controller("health")]
impl HealthController {
    fn constructor(
        health: HealthCheckService,
        memory: MemoryHealthIndicator,
        disk: DiskHealthIndicator,
    );

    /// Checks memory, disk and a custom indicator. Fails with 503 when one is down.
    #[get]
    #[apply(health_check())]
    pub async fn check() -> Result<HealthCheckResult> {
        // A custom indicator: put the ping of your database or queue here. `QUEUE_DOWN=1` shows a failing one.
        let queue = HealthCheckAttempt::new("queue", async {
            if std::env::var_os("QUEUE_DOWN").is_some() {
                return Err(HealthCheckError::new("the queue does not answer").into());
            }
            Ok(())
        })
        .with_timeout(Duration::from_secs(1));
        self.health
            .check([
                self.memory.check_rss("memory_rss", 500 * 1024 * 1024),
                self.disk.check_storage_percent("storage", "/", 0.99),
                queue,
            ])
            .await
    }
}

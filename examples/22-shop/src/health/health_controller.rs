//! The health check (`@nestjs/terminus`).

use std::time::Duration;

use pravel::prelude::*;
use pravel_auth::public;
use pravel_openapi::api_exclude;
use pravel_terminus::{HealthCheckAttempt, HealthCheckResult, HealthCheckService, health_check};

use crate::database::Database;

/// Serves `/health`.
#[controller("health")]
#[apply(public())]
#[apply(api_exclude())]
impl HealthController {
    fn constructor(health: HealthCheckService, database: Database);

    /// Asks the database for a sign of life. Fails with 503 when there is none within a second.
    #[get]
    #[apply(health_check())]
    pub async fn check() -> Result<HealthCheckResult> {
        let pool = self.database.pool().clone();
        let ping = HealthCheckAttempt::new("database", async move {
            sqlx::query("SELECT 1").execute(&pool).await?;
            Ok(())
        });
        self.health
            .check([ping.with_timeout(Duration::from_secs(1))])
            .await
    }
}

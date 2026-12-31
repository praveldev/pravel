//! The health check (`@nestjs/terminus`).

use std::time::Duration;

use pravel::prelude::*;
use pravel_auth::public;
use pravel_openapi::api_exclude;
use pravel_orm::Database;
use pravel_terminus::{HealthCheckAttempt, HealthCheckResult, HealthCheckService, health_check};

use crate::database::MainDb;

/// Serves `/health`.
#[controller("health")]
#[apply(public())]
#[apply(api_exclude())]
impl HealthController {
    fn constructor(health: HealthCheckService, database: Database<MainDb>);

    /// Asks the database for a sign of life. Fails with 503 when there is none within a second.
    #[get]
    #[apply(health_check())]
    pub async fn check() -> Result<HealthCheckResult> {
        let ping = HealthCheckAttempt::new("database", self.database.ping());
        self.health
            .check([ping.with_timeout(Duration::from_secs(1))])
            .await
    }
}

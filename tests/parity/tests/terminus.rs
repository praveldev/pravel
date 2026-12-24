//! `pravel-terminus` against `@nestjs/terminus`.
//!
//! The package is not installed and nothing was recorded. The shape of the bodies is that of section 3.1 of
//! `docs/design/0.7-schedule-terminus.md`: `status`, `info`, `error` and `details`, 200 when healthy and 503 with
//! the same JSON when a check is down.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use pravel::{Value, prelude::*};
use pravel_parity::*;
use pravel_terminus::{
    HealthCheckAttempt, HealthCheckError, HealthCheckResult, HealthCheckService, TerminusModule,
    health_check,
};
use serde_json::json;

/// Health routes.
#[controller("health")]
impl Health {
    /// Takes the service.
    fn constructor(health: HealthCheckService);

    /// Everything is up.
    #[get("up")]
    #[apply(health_check())]
    async fn up() -> Result<HealthCheckResult> {
        let database = HealthCheckAttempt::new("database", async { Ok(json!({ "pool": 2 })) });
        self.health.check([database]).await
    }

    /// One check is down, one is up.
    #[get("down")]
    #[apply(health_check())]
    async fn down() -> Result<HealthCheckResult> {
        let database = HealthCheckAttempt::new("database", async { Ok(json!({})) });
        let billing = HealthCheckAttempt::new("billing", async {
            Err::<Value, _>(HealthCheckError::new("not reachable").into())
        });
        self.health.check([database, billing]).await
    }
}

/// The application.
#[module(imports = [TerminusModule], controllers = [Health])]
struct AppModule;

/// Sends the request and returns the status and the body without the response times, which are checked to be there.
async fn get(path: &str) -> (u16, Value, Option<String>) {
    let router = serve::<AppModule>().await;
    let answer = call("GET", path).send(&router).await;
    let cache = answer.header("cache-control").map(str::to_owned);
    let (status, mut body) = answer.json();
    for group in ["info", "error", "details"] {
        for entry in body[group].as_object_mut().unwrap().values_mut() {
            assert!(
                entry
                    .as_object_mut()
                    .unwrap()
                    .remove("responseTime")
                    .is_some()
            );
        }
    }
    (status, body, cache)
}

/// TE-R1 and TE-R15: the healthy answer, with the `Cache-Control` of `@HealthCheck()`.
#[tokio::test]
async fn a_healthy_answer() {
    let database = json!({ "database": { "status": "up", "pool": 2 } });
    let body = json!({ "status": "ok", "info": database, "error": {}, "details": database });
    let cache = Some("no-cache, no-store, must-revalidate".to_owned());
    assert_eq!(get("/health/up").await, (200, body, cache));
}

/// TE-R1 and TE-R2: the unhealthy answer is a 503 with the same four fields.
#[tokio::test]
async fn an_unhealthy_answer() {
    let up = json!({ "status": "up" });
    let down = json!({ "status": "down", "message": "not reachable" });
    let body = json!({
        "status": "error",
        "info": { "database": up },
        "error": { "billing": down },
        "details": { "database": up, "billing": down },
    });
    let (status, answered, _) = get("/health/down").await;
    assert_eq!((status, answered), (503, body));
}

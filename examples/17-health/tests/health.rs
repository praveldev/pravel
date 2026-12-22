//! The health route, without a port.

#![allow(clippy::unwrap_used)]

use health::app_module::AppModule;
use pravel::prelude::*;
use pravel_testing::{Test, request};

/// The answer lists each indicator. The disk of the machine that tests may be full, so its state is not asserted.
#[tokio::test]
async fn the_route_reports_each_indicator() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let answer = request(&app).get("/health").send().await.unwrap();
    let body = answer.json::<Value>().unwrap();
    for key in ["memory_rss", "storage", "queue"] {
        assert!(body.pointer(&format!("/details/{key}/status")).is_some());
    }
    assert_eq!(
        body.pointer("/details/queue/status")
            .and_then(Value::as_str),
        Some("up")
    );
    app.close().await.unwrap();
}

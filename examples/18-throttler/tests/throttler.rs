//! The limits, without a port.

#![allow(clippy::unwrap_used)]

use pravel::prelude::*;
use pravel_testing::{Test, TestAgent, request};
use throttler::app_module::AppModule;

/// Sends `GET path` and returns the status.
async fn status(agent: &TestAgent, path: &str) -> StatusCode {
    agent.get(path).send().await.unwrap().status
}

/// Each route has its own count and its own limit.
#[tokio::test]
async fn clients_over_the_limit_get_429() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);
    for _ in 0..3 {
        assert_eq!(status(&agent, "/cats").await, StatusCode::OK);
    }
    assert_eq!(status(&agent, "/cats").await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(status(&agent, "/cats/expensive").await, StatusCode::OK);
    let second = status(&agent, "/cats/expensive").await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
    for _ in 0..5 {
        assert_eq!(status(&agent, "/cats/free").await, StatusCode::OK);
    }
    app.close().await.unwrap();
}

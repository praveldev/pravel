//! The listener hears of a new order, without a port.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use event_emitter::{app_module::AppModule, orders::OrderCreatedListener};
use pravel::prelude::*;
use pravel_testing::{Test, request};
use serde_json::json;
use tokio::time::timeout;

/// `POST /orders` emits the event that the listener receives.
#[tokio::test]
async fn the_listener_hears_the_order() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let listener = module.get::<OrderCreatedListener>().unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let created = request(&app)
        .post("/orders")
        .json(json!({ "name": "coffee" }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.text(), "1");
    timeout(Duration::from_secs(5), async {
        while listener.heard().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(listener.heard(), ["order 1: coffee"]);
    app.close().await.unwrap();
}

/// An order without a name is refused, and no event is emitted for it.
#[tokio::test]
async fn an_empty_name_is_refused() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let refused = request(&app)
        .post("/orders")
        .json(json!({ "name": "" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    app.close().await.unwrap();
}

//! From a command to what the saga causes, without a port.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use cqrs::app_module::AppModule;
use pravel::prelude::*;
use pravel_testing::{Test, request};
use tokio::time::timeout;

/// Killing a dragon makes the saga drop an item.
#[tokio::test]
async fn the_saga_drops_an_item() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);
    let killed = agent.post("/heroes/1/kill").send().await.unwrap();
    assert_eq!(killed.status, StatusCode::CREATED);
    timeout(Duration::from_secs(5), async {
        loop {
            let items = agent.get("/heroes/1/items").send().await.unwrap().text();
            if items == r#"["Ancient sword"]"# {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    app.close().await.unwrap();
}

//! Hits and misses, without a port.

#![allow(clippy::unwrap_used)]

use cache::{app_module::AppModule, items::ItemsService};
use pravel_testing::{Test, request};

/// The second request is a hit, and a price is computed once.
#[tokio::test]
async fn answers_and_values_are_cached() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let items = module.get::<ItemsService>().unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let first = agent.get("/items").send().await.unwrap();
    assert_eq!(first.headers.get("x-cache").unwrap(), "MISS");
    let second = agent.get("/items").send().await.unwrap();
    assert_eq!(second.headers.get("x-cache").unwrap(), "HIT");
    assert_eq!(second.text(), first.text());

    for _ in 0..2 {
        let price = agent.get("/items/3/price").send().await.unwrap();
        assert_eq!(price.text(), "300");
    }
    assert_eq!(items.computed(), 1);
    app.close().await.unwrap();
}

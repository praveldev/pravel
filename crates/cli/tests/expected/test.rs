//! The products routes on SQLite in memory: no port and no file is opened.

use std::sync::Arc;

use pravel::prelude::*;
use pravel_orm::{Database, OrmOptions};
use pravel_testing::{Test, request};
use serde_json::json;

use shop::database::MainDb;
use shop::migrations::Migrator;
use shop::products::ProductsModule;

/// A row of `products` is created, listed, changed and deleted, and mistakes have their status codes.
#[tokio::test]
async fn products_go_through_crud() {
    let options = OrmOptions::new("sqlite::memory:").migrations::<Migrator>();
    let database = Database::<MainDb>::connect(&options).await.unwrap();
    let module = Test::create_testing_module::<ProductsModule>()
        .override_provider::<Database<MainDb>>()
        .use_value(Arc::new(database))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let body = json!({
        "name": "name",
        "price": 1,
        "stock": 1
    });
    let created = agent.post("/products").json(&body).send().await.unwrap();
    assert_eq!(created.status, StatusCode::CREATED);
    let created: Value = created.json().unwrap();

    let taken = agent.post("/products").json(&body).send().await.unwrap();
    assert_eq!(taken.status, StatusCode::CONFLICT);
    let empty = agent.post("/products").json(json!({}));
    let empty = empty.send().await.unwrap();
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);

    let page = agent.get("/products?page=1&limit=10").send().await.unwrap();
    let page: Value = page.json().unwrap();
    assert_eq!(page, json!({ "items": [created], "total": 1 }));

    let changed = agent.patch("/products/1").json(json!({ "stock": 2 }));
    let changed = changed.send().await.unwrap();
    assert_eq!(changed.status, StatusCode::OK);
    let changed: Value = changed.json().unwrap();
    assert_eq!(changed["stock"], json!(2));
    let deleted = agent.delete("/products/1").send().await.unwrap();
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let gone = agent.get("/products/1").send().await.unwrap();
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    app.close().await.unwrap();
}

//! Products and validation, with a repository in memory, and the shop without its database.

mod common;

use common::{Shopfront, database, get, no_database, post, shop_alone, test_config, token};
use pravel::{BoxFuture, prelude::*};
use pravel_openapi::SwaggerModule;
use pravel_orm::Database;
use pravel_testing::Test;
use serde_json::json;
use shop::{
    api,
    app_module::AppModule,
    common::Page,
    config::Config,
    database::MainDb,
    products::{Product, ProductRepository, dto::CreateProductDto},
    users::Role,
};
use sqlx::PgPool;

/// Holds 25 products and stores nothing.
struct FakeProducts;

impl ProductRepository for FakeProducts {
    /// Returns the part of the ids 1 to 25 that the page asks for.
    fn page(&self, page: Page) -> BoxFuture<'_, Result<(Vec<Product>, u64)>> {
        let ids = (1..=25)
            .skip(page.offset() as usize)
            .take(page.limit as usize);
        let product = |id| Product {
            id,
            name: format!("Product {id}"),
            price_cents: 100,
            stock: 1,
        };
        Box::pin(async move { Ok((ids.map(product).collect(), 25)) })
    }

    /// Finds nothing.
    fn find(&self, _id: i64) -> BoxFuture<'_, Result<Option<Product>>> {
        Box::pin(async { Ok(None) })
    }

    /// Always fails: a test that gets here did not validate.
    fn insert(&self, _product: CreateProductDto) -> BoxFuture<'_, Result<Product>> {
        Box::pin(async { Err(NotImplementedException::new("").into()) })
    }
}

/// Creates the shop with the products in memory. Panics when it does not start.
#[allow(clippy::unwrap_used)]
async fn shop_with_fake() -> Shopfront {
    let mut app = Test::create_testing_module::<AppModule>()
        .override_provider::<Config>()
        .use_value(Arc::new(test_config()))
        .override_provider::<Database<MainDb>>()
        .use_value(database(no_database()))
        .override_provider::<dyn ProductRepository>()
        .use_value(Arc::new(FakeProducts))
        .compile()
        .await
        .unwrap()
        .create_application();
    app.init().await.unwrap();
    app
}

/// E5: the second page has the rest, and a page out of range is refused.
#[tokio::test]
async fn e5_pages() {
    let mut app = shop_with_fake().await;
    let page: Value = get(&app, "/products?page=2&limit=20", "")
        .await
        .json()
        .unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 5);
    assert_eq!((&page["total"], &page["page"]), (&json!(25), &json!(2)));
    for query in ["limit=0", "limit=101", "page=0", "page=x"] {
        let refused = get(&app, &format!("/products?{query}"), "").await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{query}");
    }
    assert_eq!(
        get(&app, "/products/99", "").await.status,
        StatusCode::NOT_FOUND
    );
    app.close().await.unwrap();
}

/// E6: every broken rule has its message. A list of values is not a DTO.
#[tokio::test]
async fn e6_every_broken_rule_is_reported() {
    let mut app = shop_with_fake().await;
    let body = json!({ "name": " ", "price_cents": -1, "stock": 1 });
    let refused = post(&app, "/products", &token(1, Role::Admin), body).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let expected = json!({
        "statusCode": 400,
        "message": ["name must have 1 to 200 characters", "price_cents must be between 0 and 100000000"],
        "error": "Bad Request",
    });
    assert_eq!(refused.json::<Value>().unwrap(), expected);
    let list = post(
        &app,
        "/products",
        &token(1, Role::Admin),
        json!(["Mug", 1, 1]),
    )
    .await;
    assert_eq!(list.status, StatusCode::BAD_REQUEST);
    app.close().await.unwrap();
}

/// E14: without the database, answers are 503 and do not say why.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e14_no_database(pool: PgPool) {
    let mut app = shop_alone(pool.clone()).await;
    assert_eq!(get(&app, "/health", "").await.status, StatusCode::OK);
    pool.close().await;
    let health = get(&app, "/health", "").await;
    assert_eq!(health.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        health.json::<Value>().unwrap()["details"]["database"]["status"],
        "down"
    );
    let products = get(&app, "/products", "").await;
    assert_eq!(products.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        products.json::<Value>().unwrap()["message"],
        "Database unavailable"
    );
    app.close().await.unwrap();
}

/// The OpenAPI document can be made: every type of the routes has a schema.
#[tokio::test]
async fn the_api_is_described() {
    let mut app = shop_with_fake().await;
    let document = SwaggerModule::create_document(&app, &api::document()).unwrap();
    assert!(document.as_value()["paths"]["/orders"]["post"].is_object());
    app.close().await.unwrap();
}

//! Orders, with the real fulfilment service in memory.

mod common;

use common::{Fakes, customer, database, get, number, order, product, shop, test_config};
use pravel::prelude::*;
use pravel_orm::Database;
use pravel_testing::{Test, request};
use serde_json::json;
use shop::{
    config::Config,
    database::MainDb,
    fulfilment::Shop,
    messages::{SHIPMENT_DISPATCHED, ShipmentDispatched},
    orders::OrdersModule,
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tokio::task::JoinSet;

/// The number of orders in the database.
const ORDERS: &str = "SELECT count(*) FROM orders";
/// The pieces in stock of all products.
const STOCK: &str = "SELECT sum(stock)::bigint FROM products";

/// E7: an order takes the stock, adds up, and is reported. E8: one sold-out product stops the whole order.
/// E12: nobody sees the order of someone else.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e7_e8_e12_orders(pool: PgPool) {
    let fakes = Fakes::start().await;
    let (ann, bob) = (
        customer(&pool, "ann@x").await,
        customer(&pool, "bob@x").await,
    );
    let mug = product(&pool, "Mug", 5).await;
    let cap = product(&pool, "Cap", 1).await;
    let mut app = shop(pool.clone(), fakes.client()).await;

    let placed = order(&app, &ann, "VN", &[cap, mug]).await;
    assert_eq!(placed.status, StatusCode::CREATED);
    let placed: Value = placed.json().unwrap();
    // Two pieces of 1000 cents, and 300 + 2 * 50 for the shipment.
    assert_eq!(
        (placed["total_cents"].as_i64(), placed["status"].as_str()),
        (Some(2400), Some("placed"))
    );
    assert_eq!(number(&pool, STOCK).await, 4);
    assert_eq!(fakes.dispatched(), [format!("TRACK-{}", placed["id"])]);

    let refused = order(&app, &ann, "VN", &[mug, cap]).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert!(
        refused
            .text()
            .contains(&format!("Product {cap} is missing or sold out"))
    );
    assert_eq!(
        (number(&pool, STOCK).await, number(&pool, ORDERS).await),
        (4, 1)
    );

    let path = format!("/orders/{}", placed["id"]);
    let found: Value = get(&app, &path, &ann).await.json().unwrap();
    assert_eq!(
        (found["items"].as_array().unwrap().len(), &found["id"]),
        (2, &placed["id"])
    );
    assert_eq!(get(&app, &path, &bob).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        get(&app, "/orders", &bob).await.json::<Value>().unwrap()["total"],
        0
    );
    app.close().await.unwrap();
    fakes.close().await;
}

/// E9: 20 orders at once for 5 pieces. Exactly five succeed.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e9_stock_is_never_oversold(options: PgPoolOptions, connect: PgConnectOptions) {
    let pool = options.max_connections(10).connect_lazy_with(connect);
    let fakes = Fakes::start().await;
    let ann = customer(&pool, "ann@x").await;
    let mug = product(&pool, "Mug", 5).await;
    let mut app = shop(pool.clone(), fakes.client()).await;
    let body = json!({ "country": "DE", "items": [{ "product_id": mug, "quantity": 1 }] });
    let mut orders = JoinSet::new();
    for _ in 0..20 {
        let order = request(&app)
            .post("/orders")
            .header("authorization", &ann)
            .json(&body);
        orders.spawn(async move { order.send().await.unwrap().status });
    }
    let statuses = orders.join_all().await;
    let count = |status| statuses.iter().filter(|found| **found == status).count();
    assert_eq!(
        (count(StatusCode::CREATED), count(StatusCode::CONFLICT)),
        (5, 15)
    );
    assert_eq!(
        (number(&pool, STOCK).await, number(&pool, ORDERS).await),
        (0, 5)
    );
    app.close().await.unwrap();
    fakes.close().await;
}

/// E10: without a price there is no order: 422 when the country is not served, 503 when the service is gone.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e10_no_price_no_order(pool: PgPool) {
    let fakes = Fakes::start().await;
    let ann = customer(&pool, "ann@x").await;
    let mug = product(&pool, "Mug", 5).await;
    let mut app = shop(pool.clone(), fakes.client()).await;
    assert_eq!(
        order(&app, &ann, "XX", &[mug]).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    fakes.close().await;
    assert_eq!(
        order(&app, &ann, "VN", &[mug]).await.status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        (number(&pool, STOCK).await, number(&pool, ORDERS).await),
        (5, 0)
    );
    app.close().await.unwrap();
}

/// E11: an event that comes twice changes the order once. `OrdersModule` is the root here: `start_microservice`
/// applies the global components of its root to messages, and `AuthGuard` of `AppModule` would refuse them.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e11_repeated_event(pool: PgPool) {
    customer(&pool, "ann@x").await;
    let sql =
        "INSERT INTO orders (user_id, country, shipping_cents, total_cents) VALUES (1, 'VN', 1, 1)";
    sqlx::query(sql).execute(&pool).await.unwrap();
    let module = Test::create_testing_module::<OrdersModule>()
        .override_provider::<Config>()
        .use_value(Arc::new(test_config()))
        .override_provider::<Database<MainDb>>()
        .use_value(database(pool.clone()));
    let service = module
        .compile()
        .await
        .unwrap()
        .start_microservice()
        .await
        .unwrap();
    for code in ["FIRST", "SECOND"] {
        let event = ShipmentDispatched {
            order_id: 1,
            tracking_code: code.to_owned(),
        };
        service
            .client::<Shop>()
            .emit(SHIPMENT_DISPATCHED, event)
            .await
            .unwrap();
    }
    let sql = "SELECT count(*) FROM orders WHERE status = 'dispatched' AND tracking_code = 'FIRST'";
    assert_eq!(number(&pool, sql).await, 1);
    service.close().await.unwrap();
}

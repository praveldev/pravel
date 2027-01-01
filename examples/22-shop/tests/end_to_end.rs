//! Both programs in one process, with real sockets for HTTP and for the messages between them.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

mod common;

use std::{net::SocketAddr, time::Duration};

use common::{customer, database, product, test_config};
use pravel::prelude::*;
use pravel_orm::Database;
use pravel_testing::Test;
use shop::{
    app_module::AppModule,
    config::Config,
    database::MainDb,
    fulfilment::{FulfilmentConfig, FulfilmentModule},
};
use sqlx::PgPool;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

/// Binds a free port and returns the listener with its address.
async fn bind() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    (listener, address)
}

/// Sends one HTTP request over a new connection and returns the status and the JSON body.
async fn http(to: SocketAddr, line: &str, token: &str, body: &str) -> (u16, Value) {
    let mut socket = TcpStream::connect(to).await.unwrap();
    let length = body.len();
    let request = format!(
        "{line} HTTP/1.1\r\nhost: shop\r\nconnection: close\r\nauthorization: {token}\r\n\
         content-type: application/json\r\ncontent-length: {length}\r\n\r\n{body}"
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await.unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap();
    (
        status.parse().unwrap(),
        pravel::serde_json::from_str(body).unwrap(),
    )
}

/// E16: an order travels to the fulfilment service and comes back as dispatched. Then both programs stop.
#[sqlx::test]
#[ignore = "needs DATABASE_URL"]
async fn e16_order_is_dispatched(pool: PgPool) {
    let token = customer(&pool, "ann@x").await;
    let mug = product(&pool, "Mug", 5).await;
    let (http_socket, http_address) = bind().await;
    let (shop_socket, shop_address) = bind().await;
    let (fulfilment_socket, fulfilment_address) = bind().await;

    let config = FulfilmentConfig {
        tcp_address: fulfilment_address,
        shop_address,
    };
    let fulfilment = Test::create_testing_module::<FulfilmentModule>()
        .override_provider::<FulfilmentConfig>()
        .use_value(Arc::new(config))
        .compile()
        .await
        .unwrap()
        .create_microservice(TcpServer::from_listener(fulfilment_socket));
    let mut shop = Test::create_testing_module::<AppModule>()
        .override_provider::<Config>()
        .use_value(Arc::new(Config {
            fulfilment_address,
            ..test_config()
        }))
        .override_provider::<Database<MainDb>>()
        .use_value(database(pool))
        .compile()
        .await
        .unwrap()
        .create_application();
    shop.connect_microservice(TcpServer::from_listener(shop_socket));
    let (stop_shop, stop_fulfilment) = (shop.shutdown_handle(), fulfilment.shutdown_handle());
    let shop = tokio::spawn(shop.listen(http_socket));
    let fulfilment = tokio::spawn(fulfilment.listen());

    let body = format!(r#"{{"country":"US","items":[{{"product_id":{mug},"quantity":2}}]}}"#);
    let (status, placed) = http(http_address, "POST /orders", &token, &body).await;
    assert_eq!((status, &placed["status"]), (201, &Value::from("placed")));
    let line = format!("GET /orders/{}", placed["id"]);
    // Nothing outside the shop can wait for the event, so the test asks again until the order has changed.
    let dispatched = async {
        loop {
            let (_, order) = http(http_address, &line, &token, "").await;
            if order["status"] == "dispatched" {
                break order;
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    let order = timeout(Duration::from_secs(5), dispatched).await.unwrap();
    assert_eq!(order["tracking_code"], format!("TRACK-{}", placed["id"]));

    stop_shop.shutdown();
    shop.await.unwrap().unwrap();
    stop_fulfilment.shutdown();
    fulfilment.await.unwrap().unwrap();
}

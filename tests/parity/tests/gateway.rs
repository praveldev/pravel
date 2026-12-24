//! A gateway that answers HTTP by asking a message service: the scenario of the sample S2, with the service and
//! the gateway in one test process on ports chosen by the system.
//!
//! The sample `examples/math` is written by `docs-writer`; this file checks the same two behaviours with the
//! parity helpers, so that they are tested whether or not the sample exists.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_parity::*;
use serde_json::json;

/// A service whose message `{"cmd":"sum"}` adds the numbers of its payload.
async fn math_service() -> Service {
    let sum = message_pattern(json!({ "cmd": "sum" }))
        .params((payload().to::<Vec<i64>>(),))
        .handler(|_: Arc<TestController>, numbers: Vec<i64>| async move {
            Ok::<_, Exception>(numbers.iter().sum::<i64>())
        });
    serve_routes(ControllerBuilder::new("").route(sum)).await
}

/// The gateway: `GET /sum` asks the service for the sum of 1, 2 and 3.
async fn gateway(client: ClientProxy<Peer>) -> axum::Router {
    let client = Arc::new(client);
    let sum = RouteBuilder::get("sum").handler(move |_: Arc<TestController>| {
        let client = client.clone();
        async move {
            let sum: i64 = client.send(json!({ "cmd": "sum" }), [1, 2, 3]).await?;
            Ok::<_, Exception>(sum)
        }
    });
    router(ControllerBuilder::new("").route(sum)).await
}

/// S2-a: the gateway returns the sum that the service computed.
#[tokio::test]
async fn s2_a_gateway_returns_the_sum() {
    let service = math_service().await;
    let router = gateway(service.client()).await;
    let answer = call("GET", "/sum").send(&router).await;
    assert_eq!(answer.json(), (200, json!(6)));
    service.stop().await.unwrap();
}

/// S2-b: when the service is stopped, the gateway answers 500 with the default body of an unknown error.
#[tokio::test]
async fn s2_b_stopped_service_is_a_500() {
    let service = math_service().await;
    let router = gateway(service.client()).await;
    assert_eq!(call("GET", "/sum").send(&router).await.status, 200);
    service.stop().await.unwrap();
    let answer = call("GET", "/sum").send(&router).await;
    assert_eq!(
        answer.json(),
        (
            500,
            json!({ "statusCode": 500, "message": "Internal server error" })
        )
    );
}

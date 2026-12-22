//! Tests of the sample: the service and the gateway run in one process. The service has no port, and HTTP is called
//! in process. One test, the hybrid application, crosses a real socket.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use microservices::{
    gateway::{GatewayModule, Math},
    hybrid::HybridModule,
    math::{Calculation, History, MathModule},
};
use pravel::prelude::*;
use pravel_testing::{Test, TestMicroservice, request};
use serde_json::json;
use tokio::net::TcpListener;

/// Starts the math service in this process, without a port.
async fn service() -> TestMicroservice {
    let module = Test::create_testing_module::<MathModule>()
        .compile()
        .await
        .unwrap();
    module.start_microservice().await.unwrap()
}

/// Creates the real gateway, with a client that calls `service`.
async fn gateway(service: &TestMicroservice) -> App<GatewayModule, AxumAdapter> {
    let module = Test::create_testing_module::<GatewayModule>()
        .override_provider::<ClientProxy<Math>>()
        .use_value(Arc::new(service.client()))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    app
}

/// Calls `GET path` and returns the status and the JSON body.
async fn get(app: &App<GatewayModule, AxumAdapter>, path: &str) -> (StatusCode, Value) {
    let response = request(app).get(path).send().await.unwrap();
    (response.status, response.json().unwrap())
}

/// S2-a: the gateway returns the sum that the service computed.
#[tokio::test]
async fn s2_a_gateway_returns_the_sum() {
    let service = service().await;
    let mut app = gateway(&service).await;
    assert_eq!(get(&app, "/sum/2/4").await, (StatusCode::OK, json!(6)));
    app.close().await.unwrap();
    service.close().await.unwrap();
}

/// S2-b: when the service has stopped, the gateway answers 500 with the default body.
#[tokio::test]
async fn s2_b_stopped_service_is_a_500() {
    let service = service().await;
    let mut app = gateway(&service).await;
    assert_eq!(get(&app, "/sum/1/1").await.0, StatusCode::OK);
    service.close().await.unwrap();
    assert_eq!(
        get(&app, "/sum/1/1").await,
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "statusCode": 500, "message": "Internal server error" })
        )
    );
    app.close().await.unwrap();
}

/// An `RpcException` of the service becomes a 400 that carries what the service sent.
#[tokio::test]
async fn rpc_exception_becomes_a_bad_request() {
    let service = service().await;
    let mut app = gateway(&service).await;
    assert_eq!(get(&app, "/divide/9/3").await.1, json!(3));
    let (status, body) = get(&app, "/divide/1/0").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        json!({
            "statusCode": 400,
            "message": "cannot divide 1 by 0",
            "error": { "code": "DIVISION_BY_ZERO", "message": "cannot divide 1 by 0" },
        })
    );
    app.close().await.unwrap();
    service.close().await.unwrap();
}

/// The gateway reports a calculation with an event, and the service notes it. In memory `emit` returns when the
/// handler has finished, so the next request already sees the effect.
#[tokio::test]
async fn event_reaches_the_service() {
    let service = service().await;
    let mut app = gateway(&service).await;
    get(&app, "/sum/20/22").await;
    let expected = Calculation {
        operation: "sum".to_owned(),
        result: 42,
    };
    assert_eq!(
        get(&app, "/history").await,
        (StatusCode::OK, json!([expected]))
    );
    app.close().await.unwrap();
    service.close().await.unwrap();
}

/// A number that is not a number is refused by the gateway itself: nothing is sent to the service.
#[tokio::test]
async fn invalid_number_is_refused_before_the_service() {
    let service = service().await;
    let mut app = gateway(&service).await;
    assert_eq!(get(&app, "/sum/x/1").await.0, StatusCode::BAD_REQUEST);
    app.close().await.unwrap();
    service.close().await.unwrap();
}

/// The hybrid application serves HTTP and messages from one set of providers. This test uses a real socket.
#[tokio::test]
async fn hybrid_application_shares_its_providers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let module = Test::create_testing_module::<HybridModule>()
        .compile()
        .await
        .unwrap();
    let history = module.get::<History>().unwrap();
    let mut app = module.create_application();
    app.connect_microservice(TcpServer::from_listener(listener));
    app.init().await.unwrap();
    let http = request(&app);
    let shutdown = app.shutdown_handle();
    let task = tokio::spawn(app.listen(0));

    let response = http.get("/math/sum/1/2").send().await.unwrap();
    assert_eq!(response.json::<Value>().unwrap(), json!(3));
    let client = ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port));
    let sum: i64 = client.send(json!({ "cmd": "sum" }), [5, 6]).await.unwrap();
    assert_eq!(sum, 11);
    let calculation = Calculation {
        operation: "sum".to_owned(),
        result: 11,
    };
    // Over a network an event is not answered, so the test waits for its effect.
    client.emit("calculation_done", calculation).await.unwrap();
    history.wait_for(1).await.unwrap();
    let response = http.get("/math/history").send().await.unwrap();
    assert_eq!(response.json::<Value>().unwrap(), json!(1));

    client.close().await;
    shutdown.shutdown();
    task.await.unwrap().unwrap();
}

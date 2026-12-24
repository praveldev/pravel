//! Messages to a service in process, without a port: rules IM1 and IM2 of 0.4.
//!
//! The in-memory client must give the answers that `TcpClient` gives (NestJS: the same handlers behind any
//! transport; the frames of TCP are covered by `rpc_exceptions.rs`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::pin;

use pravel::{ExceptionBody, prelude::*};
use pravel_parity::*;
use pravel_testing::{Test, TestMicroservice};
use serde_json::{Value as Json, json};
use tokio::net::TcpListener;

/// Name of the service.
enum Svc {}

/// Handlers of every kind of answer.
#[injectable]
struct Handlers;

#[controller("svc")]
impl Handlers {
    /// Adds numbers, for a pattern that is an object.
    #[message_pattern(json!({ "cmd": "sum" }))]
    async fn sum(&self, #[payload] numbers: Vec<i64>) -> Result<i64> {
        Ok(numbers.iter().sum())
    }

    /// Fails with an `RpcException` made from text.
    #[message_pattern("text")]
    async fn text(&self) -> Result<()> {
        Err(RpcException::new("bad").into())
    }

    /// Fails with an `RpcException` made from an object.
    #[message_pattern("object")]
    async fn object(&self) -> Result<()> {
        Err(RpcException::new(ExceptionBody::Json(json!({ "code": 7 }))).into())
    }

    /// Needs an integer, so that `ParseIntPipe` can refuse the input.
    #[message_pattern("parse")]
    async fn parse(&self, #[payload("id", ParseIntPipe)] id: i64) -> Result<i64> {
        Ok(id + 1)
    }
}

/// Serves the handlers.
#[module(controllers = [Handlers])]
struct SvcModule;

/// The requests of IM2-a, as pattern and data.
fn script() -> Vec<(Json, Json)> {
    vec![
        (json!({ "cmd": "sum" }), json!([1, 2, 3])),
        (json!("text"), Json::Null),
        (json!("object"), Json::Null),
        (json!("parse"), json!({ "id": "41" })),
        (json!("parse"), json!({ "id": "x" })),
        (json!("unknown"), Json::Null),
    ]
}

/// Sends the script through `client` and describes each answer: the value, or the error as the client reports it.
async fn run_script(client: &ClientProxy<Svc>) -> Vec<Result<Json, String>> {
    let mut answers = Vec::new();
    for (pattern, data) in script() {
        let answer = client.send::<Json>(pattern, data).await;
        answers.push(answer.map_err(|error| format!("{error:?}")));
    }
    answers
}

/// IM2-a: the same script gives the same answers in memory and over TCP: values, `RpcException` as text and as an
/// object, the refusal of a pipe and an unknown pattern.
#[tokio::test]
async fn im2_a_memory_and_tcp_give_the_same_answers() {
    let module = || Test::create_testing_module::<SvcModule>().compile();
    let service = module().await.unwrap().start_microservice().await.unwrap();
    let in_memory = run_script(&service.client::<Svc>()).await;
    service.close().await.unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = module()
        .await
        .unwrap()
        .create_microservice(TcpServer::from_listener(listener));
    let handle = server.shutdown_handle();
    let serving = tokio::spawn(server.listen());
    let tcp_client = ClientProxy::<Svc>::new(TcpClient::new("127.0.0.1", port));
    let over_tcp = run_script(&tcp_client).await;
    tcp_client.close().await;
    handle.shutdown();
    within("listen returns", serving).await.unwrap().unwrap();

    assert_eq!(in_memory, over_tcp);
    assert_eq!(in_memory[0], Ok(json!(6)));
    assert_eq!(in_memory[3], Ok(json!(42)));
    assert!(in_memory[1].as_ref().unwrap_err().contains("bad"));
    assert!(in_memory[2].as_ref().unwrap_err().contains("code"));
    for refused in [&in_memory[4], &in_memory[5]] {
        assert!(refused.is_err(), "{refused:?}");
    }
}

/// A provider whose bootstrap hook waits until the test lets it go.
struct Hold(Gate);

impl OnApplicationBootstrap for Hold {
    /// Records the start, waits at the gate, and records the end.
    async fn on_application_bootstrap(&self) -> Result<()> {
        record("bootstrap start");
        self.0.pass().await;
        record("bootstrap end");
        Ok(())
    }
}

/// Answers one message, after a provider that holds the bootstrap.
#[injectable]
struct Ready;

#[controller("ready")]
impl Ready {
    /// Answers `ok`.
    #[message_pattern("ready")]
    async fn ready(&self) -> Result<&'static str> {
        record("handler");
        Ok("ok")
    }
}

/// Has a provider with a slow bootstrap hook.
#[module(
    controllers = [Ready],
    providers = [{ provide: Hold, use_value: Hold(Gate::default()) }],
)]
struct HoldModule;

/// IM1-a: `start_microservice` returns only after `on_application_bootstrap` ended, so a client never has to wait.
/// The test gives the start a hundred turns instead of a time.
#[tokio::test]
async fn im1_a_start_waits_for_bootstrap() {
    start_journal();
    let hold = Arc::new(Hold(Gate::default()));
    let module = Test::create_testing_module::<HoldModule>()
        .override_provider::<Hold>()
        .use_value(hold.clone())
        .compile()
        .await
        .unwrap();
    let mut starting = tokio::spawn(module.start_microservice());
    hold.0.reached(1).await;
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(
        !starting.is_finished(),
        "start returned while the hook waited"
    );
    assert_eq!(take_journal(), ["bootstrap start"]);

    hold.0.open(1);
    let service: TestMicroservice = within("start returns", pin!(&mut starting))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(take_journal(), ["bootstrap end"]);
    let answer = service
        .client::<Svc>()
        .send::<Json>("ready", Json::Null)
        .await;
    assert_eq!(answer.unwrap(), json!("ok"));
    service.close().await.unwrap();
}

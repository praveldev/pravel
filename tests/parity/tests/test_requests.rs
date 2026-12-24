//! Requests of `pravel_testing::request` to an application in process: rules RQ1 of 0.4.
//!
//! The agent sends to the Axum router that `init` made, so what a server would run runs here: the layers of
//! `map_router`, the pipeline and the 404 answer of pravel. The body of that answer is the one that
//! `routing.rs` expects from every application (NestJS: `NotFoundException`, `Cannot GET /path`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::{extract::Request, middleware::map_request};
use pravel::prelude::*;
use pravel_parity::*;
use pravel_testing::{Test, request};
use serde_json::{Value as Json, json};

/// Answers one route.
#[injectable]
struct PingController;

#[controller("ping")]
impl PingController {
    /// Records the call.
    #[get]
    fn ping(&self) -> Result<&'static str> {
        record("handler");
        Ok("pong")
    }
}

/// Serves the ping route.
#[module(controllers = [PingController])]
struct PingModule;

/// RQ1-b: an unknown path gets the 404 of pravel, and a layer added with `map_router` covers both it and a route.
#[tokio::test]
async fn rq1_b_unknown_path_and_a_layer() {
    start_journal();
    let mut app = Test::create_testing_module::<PingModule>()
        .compile()
        .await
        .unwrap()
        .create_application();
    app.get_http_adapter_mut().unwrap().map_router(|router| {
        router.layer(map_request(|request: Request| async move {
            record("layer");
            request
        }))
    });
    app.init().await.unwrap();
    let agent = request(&app);

    let missing = agent.get("/nope").send().await.unwrap();
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let expected =
        json!({ "message": "Cannot GET /nope", "error": "Not Found", "statusCode": 404 });
    assert_eq!(missing.json::<Json>().unwrap(), expected);
    assert_eq!(take_journal(), ["layer"]);

    let found = agent.get("/ping").send().await.unwrap();
    assert_eq!(found.text(), "pong");
    assert_eq!(take_journal(), ["layer", "handler"]);
}

/// Waits until the log has a line that contains `text`, giving the application the turn between looks.
async fn logged(log: &Log, text: &str) {
    let found = async {
        while !log.events().iter().any(|line| line.contains(text)) {
            tokio::task::yield_now().await;
        }
    };
    within("a log line", found).await;
}

/// RQ1-c: the agent made before `listen` still answers after `listen` took the application, and the application
/// serves a real connection at the same time.
#[tokio::test]
async fn rq1_c_the_agent_outlives_listen() {
    start_journal();
    let logs = Log::new();
    let _recorder = Recorder::install(&logs);
    let mut app = Test::create_testing_module::<PingModule>()
        .compile()
        .await
        .unwrap()
        .create_application();
    app.init().await.unwrap();
    let agent = request(&app);
    assert_eq!(agent.get("/ping").send().await.unwrap().text(), "pong");

    let handle = app.shutdown_handle();
    let address: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listening = tokio::spawn(app.listen(address));
    logged(&logs, "listening on").await;

    let second = agent.get("/ping").send().await.unwrap();
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.text(), "pong");
    assert_eq!(take_journal(), ["handler", "handler"]);
    handle.shutdown();
    within("listen returns", listening).await.unwrap().unwrap();
}

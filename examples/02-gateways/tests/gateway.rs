//! Calls the gateway over a real socket, on a free port.

#![allow(clippy::unwrap_used)]

use pravel::prelude::{Value, json};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use gateways::{app_module::AppModule, attach_gateways};
use pravel_testing::Test;
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message};

/// `events` answers three frames and `identity` answers the number.
#[tokio::test]
async fn the_gateway_answers_both_messages() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    attach_gateways(&mut app).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    app.init().await.unwrap();
    let shutdown = app.shutdown_handle();
    let server = tokio::spawn(app.listen(listener));

    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut socket = connect_async(url).await.unwrap().0;
    for (event, data) in [("events", Value::Null), ("identity", json!(42))] {
        let frame = json!({ "event": event, "data": data }).to_string();
        socket.send(Message::text(frame)).await.unwrap();
    }
    let mut received = Vec::new();
    while received.len() < 4 {
        let next = timeout(Duration::from_secs(5), socket.next()).await;
        if let Message::Text(text) = next.unwrap().unwrap().unwrap() {
            received.push(pravel::serde_json::from_str::<Value>(text.as_str()).unwrap());
        }
    }
    for number in 1..=3 {
        assert!(received.contains(&json!({ "event": "events", "data": number })));
    }
    assert!(received.contains(&json!(42)));

    socket.close(None).await.unwrap();
    shutdown.shutdown();
    server.await.unwrap().unwrap();
}

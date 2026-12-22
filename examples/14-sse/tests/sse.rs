//! Reads the stream over a real socket, because it has no end.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use pravel_testing::Test;
use sse::app_module::AppModule;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

/// Two events arrive, numbered by the framework.
#[tokio::test]
async fn events_keep_coming() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let shutdown = app.shutdown_handle();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(app.listen(listener));

    let mut client = TcpStream::connect(address).await.unwrap();
    client
        .write_all(b"GET /sse HTTP/1.1\r\nhost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut received = String::new();
    timeout(Duration::from_secs(10), async {
        let mut buffer = [0; 1024];
        while !received.contains("id: 2") {
            let length = client.read(&mut buffer).await.unwrap();
            assert!(length > 0, "the stream ended");
            let bytes = buffer.get(..length).unwrap();
            received.push_str(&String::from_utf8_lossy(bytes));
        }
    })
    .await
    .unwrap();
    assert!(received.contains("content-type: text/event-stream"));
    assert!(received.contains("data: {\"hello\":\"world\"}"));

    drop(client);
    shutdown.shutdown();
    server.await.unwrap().unwrap();
}

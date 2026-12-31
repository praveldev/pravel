//! A job from the request to the worker. Jobs are taken only by an application that listens, so this opens a port.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use pravel::prelude::*;
use pravel_testing::{Test, request};
use queues::{app_module::AppModule, audio::AudioProcessor};
use serde_json::json;
use tokio::{net::TcpListener, time::timeout};

/// The answer comes first, and the worker does the job after it.
#[tokio::test]
async fn a_job_is_processed() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let processor = module.get::<AudioProcessor>().unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);
    let shutdown = app.shutdown_handle();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = tokio::spawn(app.listen(listener));

    let added = agent
        .post("/audio/transcode")
        .json(json!({ "file": "song.mp3" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status, StatusCode::ACCEPTED);
    timeout(Duration::from_secs(5), async {
        while processor.done().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(processor.done(), ["song.mp3"]);

    shutdown.shutdown();
    server.await.unwrap().unwrap();
}

/// A job without a file name is refused, so nothing is added to the queue.
#[tokio::test]
async fn an_empty_file_name_is_refused() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let refused = request(&app)
        .post("/audio/transcode")
        .json(json!({ "file": "" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    app.close().await.unwrap();
}

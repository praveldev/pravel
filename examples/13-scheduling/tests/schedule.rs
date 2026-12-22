//! The jobs run in an application that listens, so this opens a port.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use pravel_testing::Test;
use scheduling::{app_module::AppModule, tasks::TasksService};
use tokio::{net::TcpListener, time::timeout};

/// Each of the three jobs runs.
#[tokio::test]
async fn all_three_jobs_run() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let tasks = module.get::<TasksService>().unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let shutdown = app.shutdown_handle();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = tokio::spawn(app.listen(listener));

    timeout(Duration::from_secs(10), async {
        loop {
            let runs = tasks.runs();
            if runs.cron >= 1 && runs.interval >= 2 && runs.timeout == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();

    shutdown.shutdown();
    server.await.unwrap().unwrap();
}

//! The service through an application context.

#![allow(clippy::unwrap_used)]

use context::{app_module::AppModule, tasks::TasksService};
use pravel_testing::Test;

/// The context runs the init hooks, so the service answers.
#[tokio::test]
async fn the_context_initializes_the_service() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application_context().await.unwrap();
    assert_eq!(app.get::<TasksService>().sum(&[2, 3]).unwrap(), 5);
    app.close().await.unwrap();
}

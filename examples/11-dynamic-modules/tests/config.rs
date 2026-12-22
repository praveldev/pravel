//! The configured module, without a port.

#![allow(clippy::unwrap_used)]

use dynamic_modules::app_module::AppModule;
use pravel_testing::{Test, request};

/// The route answers with the text of the file that the options point to.
#[tokio::test]
async fn the_module_reads_the_configured_folder() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let answer = request(&app).get("/").send().await.unwrap();
    assert_eq!(answer.text(), "Hello world!");
    app.close().await.unwrap();
}

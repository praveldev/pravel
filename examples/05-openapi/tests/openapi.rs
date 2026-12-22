//! The document and the page, without a port.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use openapi::{app_module::AppModule, setup_swagger};
use pravel::prelude::*;
use pravel_testing::{Test, request};

/// The document has both routes and the schema of the body, and the page is served.
#[tokio::test]
async fn the_document_describes_the_routes() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    setup_swagger(&mut app);
    app.init().await.unwrap();
    let agent = request(&app);

    let answer = agent.get("/api-json").send().await.unwrap();
    let document: Value = answer.json().unwrap();
    assert_eq!(document["info"]["title"], "Cats example");
    assert_eq!(
        document["paths"]["/cats"]["post"]["summary"],
        "Create a cat."
    );
    assert!(document["paths"]["/cats/{id}"]["get"].is_object());
    assert!(document["components"]["schemas"]["CreateCatDto"].is_object());
    let page = agent.get("/api").send().await.unwrap();
    assert_eq!(page.status, StatusCode::OK);
    app.close().await.unwrap();
}

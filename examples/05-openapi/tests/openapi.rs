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
    let body = &document["components"]["schemas"]["CreateCatDto"];
    assert_eq!(body["properties"]["name"]["minLength"], 1);
    let page = agent.get("/api").send().await.unwrap();
    assert_eq!(page.status, StatusCode::OK);
    app.close().await.unwrap();
}

/// A cat without a name is refused before the handler runs.
#[tokio::test]
async fn an_empty_name_is_refused() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let body = serde_json::json!({ "name": "", "age": 3, "breed": "Siamese" });
    let refused = request(&app).post("/cats").json(body).send().await.unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    app.close().await.unwrap();
}

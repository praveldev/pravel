//! The service with a fake client: nothing is sent.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use bytes::Bytes;
use http_client::{app_module::AppModule, cats::CatApi};
use pravel::prelude::*;
use pravel_http_client::{HttpModuleOptions, HttpService};
use pravel_testing::{Test, request};
use serde_json::json;

/// The answer of the fake comes out of the route, and an error of the other service is not passed on as it is.
#[tokio::test]
async fn the_route_uses_the_client() {
    let fake = HttpService::<CatApi>::mock(
        HttpModuleOptions::new().base_url("http://cats.invalid"),
        |call| {
            let (status, body) = if call.uri().path() == "/cats/7" {
                (200, r#"{"id":7,"name":"Felix"}"#)
            } else {
                (404, "")
            };
            let mut response = http::Response::new(Bytes::from(body));
            *response.status_mut() = http::StatusCode::from_u16(status).unwrap();
            response
        },
    )
    .unwrap();
    let module = Test::create_testing_module::<AppModule>()
        .override_provider::<HttpService<CatApi>>()
        .use_value(Arc::new(fake))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let found = agent.get("/cats/7").send().await.unwrap();
    assert_eq!(
        found.json::<Value>().unwrap(),
        json!({ "id": 7, "name": "Felix" })
    );
    let missing = agent.get("/cats/8").send().await.unwrap();
    assert_eq!(missing.status, StatusCode::BAD_GATEWAY);
    app.close().await.unwrap();
}

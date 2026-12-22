//! Helpers shared by the tests that run an application.

// Clippy allows `unwrap` in test functions only, and not every test file uses every helper.
#![allow(clippy::unwrap_used, dead_code)]

use axum::{
    Router,
    body::Body,
    http::{Request, header::CONTENT_TYPE},
};
use http_body_util::BodyExt;
use pravel::prelude::*;
use tower::ServiceExt;

/// Status, content type and body of a response.
pub type Answer = (StatusCode, Option<HeaderValue>, String);

/// Creates and initializes an application, and returns its request service.
pub async fn service<M: Module>() -> Router {
    let mut app = Factory::create::<M>().await.unwrap();
    app.init().await.unwrap();
    app.get_http_service().unwrap()
}

/// Sends a request and returns the whole answer.
pub async fn send(service: &Router, request: Request<Body>) -> Answer {
    let response = service.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response.headers().get(CONTENT_TYPE).cloned();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(bytes.to_vec()).unwrap();
    (status, content_type, body)
}

/// Builds a request with a JSON body, which may be empty, and extra headers.
pub fn request(method: &str, path: &str, body: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::builder().method(method).uri(path);
    request = request.header(CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::from(body.to_owned())).unwrap()
}

/// Sends `GET path` and returns the status and the body.
pub async fn get(service: &Router, path: &str) -> (StatusCode, String) {
    let (status, _, body) = send(service, request("GET", path, "", &[])).await;
    (status, body)
}

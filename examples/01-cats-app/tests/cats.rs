//! In-process tests of the sample application. No port is opened.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::http::Request;
use cats_app::{
    app_module::AppModule,
    common::{db_error_filter::DbErrorFilter, transform_interceptor::TransformInterceptor},
    database::database::Database,
};
use pravel::{
    BoxFuture, ClassInfo, HandlerInfo, HttpRequest, HttpResponse, Metadata, NextHandler, prelude::*,
};
use pravel_testing::{Test, request};
use serde_json::json;

/// Creates the application as `main` does, initializes it and returns it with its database.
async fn app() -> (App<AppModule, AxumAdapter>, Arc<Database>) {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    // The database is private to `DatabaseModule`: only the testing module reaches it.
    let database = module.get::<Database>().unwrap();
    let mut app = module.create_application();
    app.use_global_filters(DbErrorFilter);
    app.enable_versioning(VersioningOptions::uri());
    app.init().await.unwrap();
    (app, database)
}

/// Sends `GET path`, with an `x-role` header when a role is given, and returns the status and the JSON body.
async fn get(
    app: &App<AppModule, AxumAdapter>,
    path: &str,
    role: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = request(app).get(path);
    if let Some(role) = role {
        request = request.header("x-role", role);
    }
    let response = request.send().await.unwrap();
    (response.status, response.json().unwrap())
}

/// Sends `POST /cats` for a cat named Tom and returns the status and the JSON body.
async fn create_tom(app: &App<AppModule, AxumAdapter>) -> (StatusCode, Value) {
    let response = request(app)
        .post("/cats")
        .json(json!({ "name": "Tom", "age": 3 }))
        .send()
        .await
        .unwrap();
    (response.status, response.json().unwrap())
}

/// S1-a: a reader gets the cat, wrapped by `TransformInterceptor`.
#[tokio::test]
async fn s1_a_reader_gets_a_cat() {
    let (app, _) = app().await;
    create_tom(&app).await;
    let (status, body) = get(&app, "/cats/1", Some("reader")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({ "data": { "id": 1, "name": "Tom", "age": 3 } })
    );
}

/// S1-b: `RolesGuard` rejects a caller without the role.
#[tokio::test]
async fn s1_b_missing_role_is_forbidden() {
    let (app, _) = app().await;
    let (status, body) = get(&app, "/cats/1", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["message"], "Forbidden resource");
}

/// S1-c: `ParseIntPipe` rejects an id that is not a number.
#[tokio::test]
async fn s1_c_invalid_id_is_a_bad_request() {
    let (app, _) = app().await;
    let (status, body) = get(&app, "/cats/abc", Some("reader")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["message"],
        "Validation failed (numeric string is expected)"
    );
}

/// S1-d: the second cat with the same name is a conflict, answered by `DbErrorFilter`.
#[tokio::test]
async fn s1_d_duplicate_cat_is_a_conflict() {
    let (app, _) = app().await;
    let (status, _) = create_tom(&app).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = create_tom(&app).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        body,
        json!({ "statusCode": 409, "message": "Already exists" })
    );
}

/// `#[version("2")]` puts the route at `/v2/cats/:id`. It has the guard and the decorator of the first version.
#[tokio::test]
async fn the_second_version_describes_the_cat() {
    let (app, _) = app().await;
    create_tom(&app).await;
    let (status, body) = get(&app, "/v2/cats/1", Some("reader")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "data": "Tom is 3 years old" }));
    let (status, _) = get(&app, "/v2/cats/1", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = get(&app, "/v2/cats/99", Some("reader")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A route without a version stays where it was, and is not served under a version.
#[tokio::test]
async fn unversioned_routes_keep_their_path() {
    let (app, _) = app().await;
    create_tom(&app).await;
    let (status, _) = get(&app, "/cats/1", Some("reader")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = get(&app, "/v1/cats/1", Some("reader")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A handler that answers with a complete response, as a download would.
struct Download;

impl NextHandler for Download {
    /// Returns the response. Never fails.
    fn call(&self) -> BoxFuture<'_, Result<Reply>> {
        Box::pin(async { Ok(Reply::http(HttpResponse::default())) })
    }
}

/// `TransformInterceptor` leaves a complete response alone instead of failing.
#[tokio::test]
async fn complete_responses_are_not_wrapped() {
    let (parts, ()) = Request::get("/").body(()).unwrap().into_parts();
    let body = HttpResponse::default().into_body();
    let request = HttpRequest::new(parts.method, parts.uri, parts.headers, Vec::new(), body, 0);
    let ctx = ExecutionContext::new(
        ArgumentsHost::http(request),
        Arc::new(HandlerInfo::new("download", Metadata::new())),
        Arc::new(ClassInfo::new("CatsController", Metadata::new())),
    );
    let next = CallHandler::new(&Download);
    let reply = TransformInterceptor.intercept(&ctx, next).await.unwrap();
    assert!(!reply.is_data());
}

/// The database connects in `init` and closes in `close`.
#[tokio::test]
async fn database_follows_the_application_lifecycle() {
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let database = module.get::<Database>().unwrap();
    let mut app = module.create_application();
    app.enable_versioning(VersioningOptions::uri());
    assert!(!database.is_connected());
    app.init().await.unwrap();
    assert!(database.is_connected());
    app.close().await.unwrap();
    assert!(!database.is_connected());
}

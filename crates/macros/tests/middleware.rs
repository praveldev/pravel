//! The key `middleware` of `#[module]`, and versions, compiled and run.

#![deny(warnings)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

mod common;

use std::marker::PhantomData;

use axum::{Router, body::Body, http::Request};
use common::{get, send};
use pravel::{HttpResponse, Method, prelude::*};
use tower::ServiceExt;

/// Text that middleware adds to the header `x-seen`.
struct Mark(&'static str);

/// Middleware with a dependency.
#[injectable]
struct LoggerMiddleware {
    mark: Arc<Mark>,
}

/// Adds `mark` to the header `x-seen` of the response, in front of what is there.
async fn mark(mark: &str, next: Next<'_>) -> HttpResponse {
    let mut response = next.run().await;
    let seen = response.headers().get("x-seen");
    let seen = seen.map_or("", |seen| seen.to_str().unwrap());
    let seen = format!("{mark} {seen}").trim().parse().unwrap();
    response.headers_mut().insert("x-seen", seen);
    response
}

impl Middleware for LoggerMiddleware {
    /// Marks the response.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        Ok(mark(self.mark.0, next).await)
    }
}

/// Middleware that is written as an instance.
struct Fixed(&'static str);

impl Middleware for Fixed {
    /// Marks the response.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        Ok(mark(self.0, next).await)
    }
}

/// Middleware of a generic module.
#[injectable]
struct Generic<T: Send + Sync + 'static> {
    marker: PhantomData<fn() -> T>,
}

impl<T: Send + Sync + 'static> Middleware for Generic<T> {
    /// Marks the response.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        Ok(mark("generic", next).await)
    }
}

/// Controller with an excluded route.
#[injectable]
struct CatsController;

#[controller("cats")]
impl CatsController {
    /// Answers the path itself.
    #[get]
    fn index(&self) {}

    /// Is excluded.
    #[get("health")]
    fn health(&self) {}

    /// Is not excluded, because of its method.
    #[post("health")]
    fn update(&self) {}
}

/// Controller bound by its path.
#[injectable]
struct DogsController;

#[controller("dogs")]
impl DogsController {
    /// Answers a path below the bound one.
    #[get(":id")]
    fn find(&self, id: u8) -> u8 {
        id
    }
}

/// Controller that only the generic module binds.
#[injectable]
struct BirdsController;

#[controller("birds")]
impl BirdsController {
    /// Answers the path itself.
    #[get]
    fn index(&self) {}
}

/// Exports middleware.
#[module(
    providers = [LoggerMiddleware, { provide: Mark, use_value: Mark("logger") }],
    exports = [LoggerMiddleware],
)]
struct LoggerModule;

/// Binds its own middleware.
#[module(
    providers = [Generic<T>],
    middleware = [{ apply: [Generic<T>], for_routes: [BirdsController] }],
)]
struct GenericModule<T: Send + Sync + 'static>;

/// A constant path.
const HEALTH: &str = "cats/none";

/// Binds imported middleware and an instance.
#[module(
    imports = [LoggerModule, GenericModule<u8>],
    controllers = [CatsController, DogsController, BirdsController],
    middleware = [
        {
            apply: [LoggerMiddleware, Fixed("fixed")],
            exclude: [RouteInfo::new(Method::GET, "cats/health"), { HEALTH }],
            for_routes: [CatsController, "dogs"],
        },
        { apply: [LoggerMiddleware], for_routes: ["dogs", RouteInfo::path("cats/health")] },
    ],
)]
struct AppModule;

/// Sends a request and returns the header `x-seen`.
async fn seen(http: &Router, method: Method, path: &str) -> String {
    let request = Request::builder().method(method).uri(path);
    let request = request.body(Body::empty()).unwrap();
    let response = http.clone().oneshot(request).await.unwrap();
    assert!(response.status().is_success(), "{path}");
    let seen = response.headers().get("x-seen");
    seen.map_or(String::new(), |seen| seen.to_str().unwrap().to_owned())
}

/// MW7: bindings run in order, for the controllers and paths they name, except the excluded routes.
#[tokio::test]
async fn mw7_middleware() {
    let http = common::service::<AppModule>().await;
    for (method, path, expected) in [
        (Method::GET, "/cats", "logger fixed"),
        (Method::GET, "/cats/health", "logger"),
        (Method::POST, "/cats/health", "logger fixed logger"),
        (Method::GET, "/dogs/1", "logger fixed logger"),
        (Method::GET, "/birds", "generic"),
    ] {
        assert_eq!(
            seen(&http, method.clone(), path).await,
            expected,
            "{method} {path}"
        );
    }
}

/// Controller with versions.
#[injectable]
struct VersionedController;

#[controller("versions", version = "1")]
impl VersionedController {
    /// Has the version of the controller.
    #[get]
    fn first(&self) -> &'static str {
        "first"
    }

    /// Has its own, and answers requests without one.
    #[get]
    #[version("2", VERSION_NEUTRAL)]
    fn second(&self) -> &'static str {
        "second"
    }

    /// Handles a message, which has no version.
    #[message_pattern("versions")]
    fn message(&self) {}
}

/// Controller with a list of versions.
#[injectable]
struct ListController;

#[controller(version = ["3", "4"])]
impl ListController {
    /// Has the versions of the controller.
    #[get("list")]
    fn list(&self) -> &'static str {
        "list"
    }

    /// Answers without a version only.
    #[get("neutral")]
    #[version(VERSION_NEUTRAL)]
    fn neutral(&self) -> &'static str {
        "neutral"
    }
}

/// Lists the controllers.
#[module(controllers = [VersionedController, ListController])]
struct VersionedModule;

/// Creates the application with `options`.
async fn versioned(options: VersioningOptions) -> Router {
    let mut app = Factory::create::<VersionedModule>().await.unwrap();
    app.enable_versioning(options);
    app.init().await.unwrap();
    app.get_http_service().unwrap()
}

/// VR4: versions in the path.
#[tokio::test]
async fn vr4_versions_in_the_path() {
    let http = versioned(VersioningOptions::uri()).await;
    for (path, expected) in [
        ("/v1/versions", Some("first")),
        ("/v2/versions", Some("second")),
        ("/versions", Some("second")),
        ("/v3/versions", None),
        ("/v3/list", Some("list")),
        ("/v4/list", Some("list")),
        ("/list", None),
        ("/neutral", Some("neutral")),
        ("/v3/neutral", None),
    ] {
        let (status, body) = get(&http, path).await;
        assert_eq!(
            (status == StatusCode::OK).then_some(body.as_str()),
            expected,
            "{path}"
        );
    }
}

/// VR4: versions in a header.
#[tokio::test]
async fn vr4_versions_in_a_header() {
    let http = versioned(VersioningOptions::header("x-version")).await;
    for (headers, expected) in [
        (&[("x-version", "1")][..], "first"),
        (&[("x-version", "2")], "second"),
        (&[], "second"),
    ] {
        let request = common::request("GET", "/versions", "", headers);
        assert_eq!(send(&http, request).await.2, expected);
    }
}

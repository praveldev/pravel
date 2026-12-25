//! The body limit of one route or controller (`BODY_LIMIT`), rules BL-1 to BL-6 and BL-8 of pravel 0.2.
//!
//! NestJS has no such limit of its own: an application configures the Express parser for some paths, as in
//! `consumer.apply(json({ limit: '6mb' })).forRoutes('uploads')`. The status of a body that is too large, 413, is the
//! same. The application of these tests allows 16 bytes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use axum::Router;
use pravel::{
    BODY_LIMIT, Decorators, HttpResponse, Route, VersioningOptions, default_exception_reply,
    prelude::*,
};
use pravel_openapi::{DocumentBuilder, SwaggerModule};
use pravel_parity::*;

/// The limit of the application, in bytes.
const APP: usize = 16;

/// Initializes an application with the limit [`APP`].
async fn limited<M: Module>(mut app: App<M, AxumAdapter>) -> Router {
    app.set_body_limit(APP);
    start(&mut app).await
}

/// Sends a POST request with a body of `size` bytes and returns the answer.
async fn post(router: &Router, path: &str, size: usize) -> Answer {
    call("POST", path)
        .body("text/plain", "x".repeat(size))
        .send(router)
        .await
}

/// Asserts that a route takes a body of exactly `limit` bytes and refuses one byte more with 413.
async fn assert_limit(router: &Router, path: &str, limit: usize) {
    let answer = post(router, path, limit).await;
    assert_eq!(answer.plain(), (201, limit.to_string().as_str()), "{path}");
    let answer = post(router, path, limit + 1).await;
    assert_eq!(answer.json().0, 413, "{path}");
}

/// Reads the body of the request and returns its size. Fails with 413 when it is too large.
async fn size(host: &ArgumentsHost) -> Result<usize> {
    Ok(host.switch_to_http()?.get_request().bytes().await?.len())
}

/// Routes with a limit above, below and equal to that of the application.
#[injectable]
struct RoutesController;

#[controller("routes")]
impl RoutesController {
    /// Takes more than the application allows.
    #[post("raised")]
    #[set_metadata(BODY_LIMIT, 32)]
    async fn raised(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }

    /// Takes less than the application allows.
    #[post("lowered")]
    #[set_metadata(BODY_LIMIT, 8)]
    async fn lowered(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }

    /// Has no limit of its own.
    #[post("plain")]
    async fn plain(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }
}

/// A controller that raises the limit, with a route that lowers it.
#[injectable]
struct RaisedController;

#[controller("raised")]
#[set_metadata(BODY_LIMIT, 32)]
impl RaisedController {
    /// Has the limit of the controller.
    #[post("inherited")]
    async fn inherited(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }

    /// Has a lower limit than the controller.
    #[post("own")]
    #[set_metadata(BODY_LIMIT, 8)]
    async fn own(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }
}

/// A controller that lowers the limit, with a route that raises it.
#[injectable]
struct LoweredController;

#[controller("lowered")]
#[set_metadata(BODY_LIMIT, 8)]
impl LoweredController {
    /// Has a higher limit than the controller.
    #[post("own")]
    #[set_metadata(BODY_LIMIT, 32)]
    async fn own(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }
}

/// The three controllers.
#[module(controllers = [RoutesController, RaisedController, LoweredController])]
struct LimitsModule;

/// BL-1: the limit of a route may be higher or lower than that of the application, and is inclusive. A route
/// without one keeps that of the application.
#[tokio::test]
async fn bl1_a_route_against_application() {
    let router = limited(launch::<LimitsModule>().await).await;
    assert_limit(&router, "/routes/raised", 32).await;
    assert_limit(&router, "/routes/lowered", 8).await;
    assert_limit(&router, "/routes/plain", APP).await;
}

/// BL-1: the limit of a method wins over that of its controller, in both directions.
#[tokio::test]
async fn bl1_b_method_against_controller() {
    let router = limited(launch::<LimitsModule>().await).await;
    assert_limit(&router, "/raised/inherited", 32).await;
    assert_limit(&router, "/raised/own", 8).await;
    assert_limit(&router, "/lowered/own", 32).await;
}

/// Creates a route whose handler answers the size of the body.
fn sized(route: RouteBuilder<()>) -> Route<TestController> {
    route
        .params((context(),))
        .handler(|_: Arc<TestController>, ctx: ExecutionContext| async move {
            Ok::<_, Exception>(size(&ctx).await?.to_string())
        })
}

/// BL-1: the builder and a set of decorators give the same limits as the macros.
#[tokio::test]
async fn bl1_c_builder_and_decorators() {
    let controller = ControllerBuilder::new("raised")
        .set_metadata(&BODY_LIMIT, 32)
        .route(sized(RouteBuilder::post("inherited")))
        .route(sized(
            RouteBuilder::post("own").set_metadata(&BODY_LIMIT, 8),
        ))
        .route(sized(
            RouteBuilder::post("applied").apply(Decorators::new().set_metadata(&BODY_LIMIT, 24)),
        ));
    let router = limited(app(controller).await).await;
    assert_limit(&router, "/raised/inherited", 32).await;
    assert_limit(&router, "/raised/own", 8).await;
    assert_limit(&router, "/raised/applied", 24).await;
}

/// Middleware that reads the body before the route does, and records its size.
#[injectable]
struct ReadingMiddleware;

impl Middleware for ReadingMiddleware {
    /// Reads the body and continues. Fails with 413 when it is too large.
    async fn handle(&self, host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        record(format!("middleware {}", size(host).await?));
        Ok(next.run().await)
    }
}

/// The routes behind [`ReadingMiddleware`].
#[module(
    controllers = [RoutesController],
    providers = [ReadingMiddleware],
    middleware = [{ apply: [ReadingMiddleware], for_routes: [RoutesController] }],
)]
struct ReadingModule;

/// Global filter that records the failure and what reading the body gives, and answers as the default filter does.
struct ReadingFilter;

impl ExceptionFilter for ReadingFilter {
    type Exception = Exception;

    /// Reads the body, with the limit that the request has at this point.
    async fn catch(&self, exception: &Exception, host: &ArgumentsHost) -> Result<Reply> {
        let read = match size(host).await {
            Ok(size) => size.to_string(),
            Err(_) => "too large".to_owned(),
        };
        record(format!("filter {read}"));
        Ok(default_exception_reply(exception))
    }
}

/// BL-2: the limit is in effect before the middleware of the route, whose failure goes to the global filters.
#[tokio::test]
async fn bl2_middleware_reads_with_the_limit_of_the_route() {
    let mut app = launch::<ReadingModule>().await;
    app.use_global_filters(ReadingFilter);
    let router = limited(app).await;
    take_journal();
    assert_limit(&router, "/routes/raised", 32).await;
    assert_eq!(take_journal(), ["middleware 32", "filter too large"]);
    assert_limit(&router, "/routes/lowered", 8).await;
    assert_eq!(take_journal(), ["middleware 8", "filter too large"]);
}

/// Two versions of one path, with different limits.
#[injectable]
struct VersionedController;

#[controller("cats")]
impl VersionedController {
    /// Version 1 takes little.
    #[post]
    #[version("1")]
    #[set_metadata(BODY_LIMIT, 8)]
    async fn first(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }

    /// Version 2 takes more.
    #[post]
    #[version("2")]
    #[set_metadata(BODY_LIMIT, 32)]
    async fn second(&self, #[context] ctx: ExecutionContext) -> Result<String> {
        Ok(size(&ctx).await?.to_string())
    }
}

/// The versioned controller.
#[module(controllers = [VersionedController])]
struct VersionedModule;

/// Sends `size` bytes to `/cats` with a version in the header, and returns the status.
async fn post_version(router: &Router, version: &str, size: usize) -> u16 {
    let call = call("POST", "/cats").header("x-api-version", version);
    let answer = call.body("text/plain", "x".repeat(size)).send(router).await;
    answer.status.as_u16()
}

/// BL-3 and BL-4: with the version in a header, a request gets the limit of its own version, and one for an unknown
/// version keeps that of the application.
#[tokio::test]
async fn bl3_each_version_has_its_limit() {
    let mut app = launch::<VersionedModule>().await;
    app.enable_versioning(VersioningOptions::header("x-api-version"))
        .use_global_filters(ReadingFilter);
    let router = limited(app).await;
    for (version, size, status) in [("1", 8, 201), ("1", 9, 413), ("2", 32, 201), ("2", 33, 413)] {
        let answered = post_version(&router, version, size).await;
        assert_eq!(answered, status, "version {version}, {size} bytes");
    }
    take_journal();
    assert_eq!(post_version(&router, "3", APP).await, 404);
    assert_eq!(post_version(&router, "3", APP + 1).await, 404);
    assert_eq!(take_journal(), ["filter 16", "filter too large"]);
}

/// BL-4: a request without a route keeps the limit of the application, also next to a route that raises it, and the
/// middleware of that route does not run.
#[tokio::test]
async fn bl4_unmatched_request() {
    let mut app = launch::<ReadingModule>().await;
    app.use_global_filters(ReadingFilter);
    let router = limited(app).await;
    take_journal();
    assert_eq!(post(&router, "/nothing", APP).await.json().0, 404);
    assert_eq!(post(&router, "/nothing", APP + 1).await.json().0, 404);
    assert_eq!(take_journal(), ["filter 16", "filter too large"]);
}

/// BL-5: a guard that sets the limit of the request wins over the metadata, because it runs later.
#[tokio::test]
async fn bl5_a_guard_wins_over_the_metadata() {
    let raising = guard(|ctx| {
        ctx.switch_to_http()?.get_request().set_body_limit(32);
        Ok(true)
    });
    let route = RouteBuilder::post("x")
        .set_metadata(&BODY_LIMIT, 8)
        .use_guards(raising);
    let router = limited(app(ControllerBuilder::new("").route(sized(route))).await).await;
    assert_limit(&router, "/x", 32).await;
}

/// BL-6: a body taken as a stream is not limited, on a route with a limit either.
#[tokio::test]
async fn bl6_a_taken_body_is_not_limited() {
    let route = RouteBuilder::post("x")
        .set_metadata(&BODY_LIMIT, 8)
        .params((context(),))
        .handler(|_: Arc<TestController>, ctx: ExecutionContext| async move {
            let body = ctx.switch_to_http()?.get_request().take_body();
            let body = axum::body::Body::new(body.expect("nobody read the body"));
            let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            Ok::<_, Exception>(bytes.len().to_string())
        });
    let router = limited(app(ControllerBuilder::new("").route(route)).await).await;
    assert_eq!(post(&router, "/x", 100).await.plain(), (201, "100"));
}

/// Returns the OpenAPI document of an application with one route, `POST /cats`.
async fn document(route: RouteBuilder<()>) -> Value {
    let mut app = app(ControllerBuilder::new("cats").route(sized(route))).await;
    app.init().await.unwrap();
    let config = DocumentBuilder::new().build();
    let document = SwaggerModule::create_document(&app, &config).unwrap();
    document.as_value().clone()
}

/// BL-8: the OpenAPI document is the same with and without the key.
#[tokio::test]
async fn bl8_the_openapi_document_does_not_change() {
    let limited = RouteBuilder::post("").set_metadata(&BODY_LIMIT, 8);
    let with = document(limited).await;
    assert!(with["paths"]["/cats"]["post"].is_object(), "{with}");
    assert_eq!(with, document(RouteBuilder::post("")).await);
}

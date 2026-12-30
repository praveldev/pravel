//! Versioned routes and HEAD through a real Axum router (VR3 and SS5-c of the design notes).

use axum::{Router, body::Body, extract::Request};
use http_body_util::BodyExt;
use pravel_common::*;
use pravel_core::*;
use tower::ServiceExt;

use super::*;

/// Module that owns the controller of these tests.
struct Cats {
    controller: Arc<CatsController>,
}

/// Controller with one path in two versions, and a route that is not versioned.
struct CatsController;

impl CatsController {
    /// Answers for version 1.
    async fn first(self: Arc<Self>) -> Result<&'static str> {
        Ok("v1")
    }

    /// Answers for version 2.
    async fn second(self: Arc<Self>) -> Result<&'static str> {
        Ok("v2")
    }
}

impl Module for Cats {
    type Imports = ();

    /// Creates the controller.
    async fn create((): ()) -> Result<Self> {
        Ok(Self {
            controller: Arc::new(CatsController),
        })
    }

    /// Registers the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.controller, ());
    }
}

impl Controller for CatsController {
    type Injectables = ();

    /// Declares `GET cats` in the versions 1 and 2.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("cats")
            .route(RouteBuilder::get("").version("1").handler(Self::first))
            .route(RouteBuilder::get("").version("2").handler(Self::second))
    }
}

/// Creates the application with versioning in the header `X-API-Version`, lets `adapt` change the router, and
/// returns the router.
async fn router(adapt: impl FnOnce(Router) -> Router + Send + 'static) -> Router {
    pravel_core::__private::mark_started();
    let mut app = Factory::create_with_adapter::<Cats, _>(AxumAdapter::new())
        .await
        .unwrap();
    app.enable_versioning(VersioningOptions::header("X-API-Version"));
    app.get_http_adapter_mut().unwrap().map_router(adapt);
    app.init().await.unwrap();
    app.get_http_service().unwrap()
}

/// Sends a request in process. Returns the status and the body.
async fn send(router: &Router, method: &str, uri: &str, header: Option<&str>) -> (u16, String) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(version) = header {
        request = request.header("x-api-version", version);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// VR3-a: the header chooses the handler, and a version nobody has is a 404.
#[tokio::test]
async fn vr3_a_the_header_chooses_the_handler() {
    let router = router(|router| router).await;
    assert_eq!(
        send(&router, "GET", "/cats", Some("1")).await,
        (200, "v1".into())
    );
    assert_eq!(
        send(&router, "GET", "/cats", Some("2")).await,
        (200, "v2".into())
    );
    let (status, body) = send(&router, "GET", "/cats", Some("3")).await;
    assert_eq!(status, 404);
    assert!(body.contains("Cannot GET /cats"), "{body}");
}

/// VR3-e: a Tower layer that writes the header from a query parameter replaces the CUSTOM versioning of NestJS.
#[tokio::test]
async fn vr3_e_a_layer_writes_the_version_header() {
    let router = router(|router| {
        router.layer(axum::middleware::map_request(
            |mut request: Request| async move {
                let query = request.uri().query().unwrap_or_default();
                let version = query
                    .strip_prefix("api=")
                    .and_then(|value| value.parse().ok());
                if let Some(version) = version {
                    request.headers_mut().insert("x-api-version", version);
                }
                request
            },
        ))
    })
    .await;
    assert_eq!(
        send(&router, "GET", "/cats?api=2", None).await,
        (200, "v2".into())
    );
    assert_eq!(
        send(&router, "GET", "/cats?api=1", None).await,
        (200, "v1".into())
    );
}

/// SS5-c: HEAD on a versioned GET route answers with the headers of the chosen version and no body.
#[tokio::test]
async fn ss5_c_head_follows_the_get_route() {
    let router = router(|router| router).await;
    assert_eq!(
        send(&router, "HEAD", "/cats", Some("2")).await,
        (200, String::new())
    );
    assert_eq!(send(&router, "HEAD", "/cats", Some("9")).await.0, 404);
}

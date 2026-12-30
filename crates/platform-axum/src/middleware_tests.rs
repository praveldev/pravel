//! Middleware bindings against the spellings of a path that the Axum router serves (MW-R3).

use axum::{Router, body::Body, extract::Request};
use pravel_common::*;
use pravel_core::*;
use tower::ServiceExt;

use super::*;

/// Middleware that marks the response, so that a test sees whether it ran.
struct Mark;

impl Middleware for Mark {
    /// Adds the header `x-mw` to the response of the rest of the chain.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        let mut response = next.run().await;
        response
            .headers_mut()
            .insert("x-mw", HeaderValue::from_static("1"));
        Ok(response)
    }
}

/// Controller with the one route `GET cats/:id`.
struct Cats;

impl Cats {
    /// Answers with the id, decoded by the router.
    async fn show(self: Arc<Self>, id: Value) -> Result<Value> {
        Ok(id)
    }
}

impl Controller for Cats {
    type Injectables = ();

    /// Declares the route.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("cats").route(
            RouteBuilder::get(":id")
                .params((param("id"),))
                .handler(Self::show),
        )
    }
}

/// Module that binds `Mark` as `bind` says.
struct Bound(Arc<Cats>);

/// Binds `Mark` to the routes of the module.
type Bind = fn(&mut ModuleBuilder);

impl Module for Bound {
    type Imports = ();

    /// Creates the controller.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(Arc::new(Cats)))
    }

    /// Registers the controller, and the middleware by `BIND`.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.0, ());
        BIND.get()(module);
    }
}

thread_local! {
    /// How the module of the current test binds the middleware.
    static BIND: std::cell::Cell<Bind> = std::cell::Cell::new(|_| {});
}

/// Sends `GET target` and returns the status, and whether the middleware ran.
async fn marked(router: &Router, target: &str) -> (u16, bool) {
    let request = Request::builder().uri(target).body(Body::empty()).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let ran = response.headers().contains_key("x-mw");
    (response.status().as_u16(), ran)
}

/// Starts the application with the binding `bind`.
async fn router(bind: Bind) -> Router {
    pravel_core::__private::mark_started();
    BIND.set(bind);
    let mut app = Factory::create_with_adapter::<Bound, _>(AxumAdapter::new())
        .await
        .unwrap();
    app.init().await.unwrap();
    app.get_http_service().unwrap()
}

/// A binding for `GET cats/health` runs for every spelling that the router gives to `cats/:id` as that id; the router
/// itself refuses a path that decodes to invalid UTF-8 and an empty segment, and it passes a broken escape on as it is
/// and serves a trailing slash.
#[tokio::test]
async fn a_binding_applies_to_every_spelling_the_router_serves() {
    let router = router(|module| {
        let health = RouteInfo::new(Method::GET, "cats/health");
        module.apply(Mark).for_routes([health]);
    })
    .await;
    let cases = [
        ("/cats/health", (200, true)),
        ("/cats/he%61lth", (200, true)),
        ("/cats/HEALTH", (200, true)),
        ("/cats/a%2Fb", (200, true)),
        ("/cats/1", (200, false)),
        ("/cats/%zz", (200, true)),
        ("/cats/%FF", (400, false)),
        ("/cats/health/", (200, true)),
        ("/cats//health", (404, false)),
    ];
    for (target, expected) in cases {
        assert_eq!(marked(&router, target).await, expected, "{target}");
    }
}

/// An exclusion of `GET cats/health` leaves out the spellings that decode to exactly that segment, and no other.
#[tokio::test]
async fn an_exclusion_leaves_out_only_what_decodes_to_its_path() {
    let router = router(|module| {
        let health = RouteInfo::new(Method::GET, "cats/health");
        module.apply(Mark).exclude(health).for_routes(["cats"]);
    })
    .await;
    let cases = [
        ("/cats/health", (200, false)),
        ("/cats/he%61lth", (200, false)),
        ("/cats/HEALTH", (200, true)),
        ("/cats/a%2Fb", (200, true)),
        ("/cats/%zz", (200, true)),
        ("/cats/health/", (200, false)),
        ("/cats/1", (200, true)),
    ];
    for (target, expected) in cases {
        assert_eq!(marked(&router, target).await, expected, "{target}");
    }
}

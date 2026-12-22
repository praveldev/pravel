//! `#[apply]`, `#[route]`, versioned routes and parameters without an attribute, compiled and run.

#![deny(warnings)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Mutex;

use axum::Router;
use common::{get, request, send, service};
use pravel::{
    BoxFuture, ConnectedServer, Decorators, GlobalEnhancers, HandlerRegistry, Method,
    RunningServer, prelude::*,
};
use serde::{Deserialize, Serialize};

/// Metadata that several decorators set.
static LABEL: MetadataKey<&'static str> = MetadataKey::new("label");

/// Metadata of a decorator on the block.
static AREA: MetadataKey<&'static str> = MetadataKey::new("area");

/// Guards in the order they ran, for the one test that reads them.
static GUARDS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Guard that records its name.
struct Named(&'static str);

impl CanActivate for Named {
    /// Records the call and allows it.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        GUARDS.lock().unwrap().push(self.0);
        Ok(true)
    }
}

/// Guard that rejects everything.
struct Closed;

impl CanActivate for Closed {
    /// Refuses the call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(false)
    }
}

/// Decorator with a guard.
fn guarded(name: &'static str) -> Decorators {
    Decorators::new().use_guards(Named(name))
}

/// Decorator with metadata.
fn label(text: &'static str) -> Decorators {
    Decorators::new().set_metadata(&LABEL, text)
}

/// Controller with custom decorators.
#[injectable]
struct DecoratedController;

#[controller("decorated")]
#[use_guards(Named("class top"))]
#[apply(Decorators::new().set_metadata(&AREA, "cats").use_guards(Named("class bottom")))]
impl DecoratedController {
    /// Has a guard above the decorators.
    #[get("order")]
    #[use_guards(Named("a"), Named("b"))]
    #[apply(guarded("c"))]
    #[apply(guarded("d"))]
    fn order(&self) {}

    /// Has metadata twice, and that of the class.
    #[get("metadata")]
    #[apply(label("top"))]
    #[apply(label("bottom"))]
    fn metadata(&self, #[context] ctx: ExecutionContext) -> String {
        let label = ctx.get_handler().metadata().get(&LABEL);
        let area = ctx.get_class().metadata().get(&AREA);
        format!(
            "{label:?} {area:?} {:?}",
            ctx.get_class().metadata().get(&LABEL)
        )
    }

    /// Has the attribute above the decorator, which therefore wins.
    #[get("mixed")]
    #[set_metadata(LABEL, "attribute")]
    #[apply(label("decorator"))]
    fn mixed(&self, #[context] ctx: ExecutionContext) -> String {
        format!("{:?}", ctx.get_handler().metadata().get(&LABEL))
    }
}

/// Lists the controller.
#[module(controllers = [DecoratedController])]
struct DecoratedModule;

/// CD2-a, CD2-b, CD2-c: decorators run from the bottom up, the top value wins, and a class keeps its own metadata.
#[tokio::test]
async fn cd2_order_of_decorators() {
    let http = service::<DecoratedModule>().await;
    get(&http, "/decorated/order").await;
    let guards = std::mem::take(&mut *GUARDS.lock().unwrap());
    assert_eq!(guards, ["class bottom", "class top", "d", "c", "a", "b"]);
    let (_, body) = get(&http, "/decorated/metadata").await;
    assert_eq!(body, r#"Some("top") Some("cats") None"#);
    let (_, body) = get(&http, "/decorated/mixed").await;
    assert_eq!(body, r#"Some("attribute")"#);
}

/// What the handlers of the test transport listen to.
struct Topic(&'static str);

/// The kind of context of the test transport.
const KIND: ContextType = ContextType::Custom("topic");

/// Controller whose routes start with an expression.
#[injectable]
struct BuiltController;

#[controller("built")]
impl BuiltController {
    /// Is a GET route.
    #[route(RouteBuilder::get("x/:id"))]
    #[http_code(StatusCode::ACCEPTED)]
    fn http(&self, #[param("id")] id: u8) -> u8 {
        id
    }

    /// Is refused by its decorator.
    #[route(RouteBuilder::get("closed"))]
    #[apply(Decorators::new().use_guards(Closed))]
    fn closed(&self) {}

    /// Handles a topic.
    #[route(RouteBuilder::for_transport(KIND, Topic("news")))]
    fn topic(&self, #[custom(custom_typed(|_| Ok(1_u8)))] _one: u8) {}
}

/// Lists the controller.
#[module(controllers = [BuiltController])]
struct BuiltModule;

/// Server that writes down the handlers it finds.
struct TopicServer(Arc<Mutex<Vec<String>>>);

impl ConnectedServer for TopicServer {
    /// Records binding and name of every handler. Fails when one is invalid.
    fn register(&mut self, handlers: &HandlerRegistry<'_>) -> Result<(), AppError> {
        for handler in handlers.compile::<Topic>(&GlobalEnhancers::default(), false)? {
            let found = format!("{} {}", handler.binding().0, handler.name());
            self.0.lock().unwrap().push(found);
        }
        Ok(())
    }

    /// Serves nothing until the shutdown. Never fails.
    fn start(
        self: Box<Self>,
        shutdown: BoxFuture<'static, ()>,
    ) -> BoxFuture<'static, Result<RunningServer, AppError>> {
        let running: RunningServer = Box::pin(async {
            shutdown.await;
            Ok(())
        });
        Box::pin(std::future::ready(Ok(running)))
    }
}

/// Initializes `M` with a [`TopicServer`]. Returns the application and the handlers of the server, or the error.
async fn with_topics<M: Module>() -> Result<(App<M, AxumAdapter>, Vec<String>), AppError> {
    let found = Arc::new(Mutex::new(Vec::new()));
    let mut app = Factory::create::<M>().await?;
    app.connect(TopicServer(found.clone()));
    app.init().await?;
    let found = found.lock().unwrap().clone();
    Ok((app, found))
}

/// CD4-a, CD4-b: an expression starts an HTTP route or a handler of another transport.
#[tokio::test]
async fn cd4_routes_from_expressions() {
    let (app, topics) = with_topics::<BuiltModule>().await.unwrap();
    assert_eq!(topics, ["news BuiltController::topic"]);
    let http = app.get_http_service().unwrap();
    assert_eq!(
        get(&http, "/built/x/7").await,
        (StatusCode::ACCEPTED, "7".to_owned())
    );
    assert_eq!(get(&http, "/built/closed").await.0, StatusCode::FORBIDDEN);
}

/// Controller whose handler reads a body that its transport does not have.
#[injectable]
struct WrongController;

#[controller]
impl WrongController {
    /// Reads an HTTP body.
    #[route(RouteBuilder::for_transport(KIND, Topic("wrong")))]
    fn wrong(&self, #[body] _body: Value) {}
}

/// Lists the controller.
#[module(controllers = [WrongController])]
struct WrongModule;

/// CD4-b: a source of another transport fails `init`.
#[tokio::test]
async fn cd4_b_wrong_context() {
    let result = with_topics::<WrongModule>().await;
    assert!(matches!(result, Err(AppError::InvalidHandler { .. })));
}

/// Controller with the methods beyond the usual five.
#[injectable]
struct MethodsController;

#[controller("methods")]
impl MethodsController {
    /// Answers every method.
    #[all("x")]
    fn any(&self) -> &'static str {
        "all"
    }

    /// Wins for GET.
    #[get("x")]
    fn one(&self) -> &'static str {
        "get"
    }

    /// Answers OPTIONS.
    #[options("y")]
    fn options(&self) -> &'static str {
        "options"
    }

    /// Answers GET.
    #[get("y")]
    fn y(&self) -> &'static str {
        "y"
    }

    /// Wins over the HEAD answer of GET.
    #[head("y")]
    #[http_code(StatusCode::NO_CONTENT)]
    fn head(&self) {}

    /// Answers GET, as a stream does.
    #[sse("events")]
    fn events(&self, filter: Filter) -> u8 {
        filter.page
    }
}

/// Lists the controller.
#[module(controllers = [MethodsController])]
struct MethodsModule;

/// SM1-a, SM1-b, SM1-c: the other methods, and which route wins.
#[tokio::test]
async fn sm1_other_methods() {
    let http = service::<MethodsModule>().await;
    for (method, path, status, body) in [
        ("GET", "/methods/x", StatusCode::OK, "get"),
        ("POST", "/methods/x", StatusCode::OK, "all"),
        ("PATCH", "/methods/x", StatusCode::OK, "all"),
        ("OPTIONS", "/methods/x", StatusCode::OK, "all"),
        ("OPTIONS", "/methods/y", StatusCode::OK, "options"),
        ("GET", "/methods/y", StatusCode::OK, "y"),
        ("HEAD", "/methods/y", StatusCode::NO_CONTENT, ""),
        ("GET", "/methods/events?page=4", StatusCode::OK, "4"),
    ] {
        let answer = send(&http, request(method, path, "", &[])).await;
        assert_eq!(
            (answer.0, answer.2.as_str()),
            (status, body),
            "{method} {path}"
        );
    }
}

/// A query.
#[derive(Deserialize)]
struct Filter {
    page: u8,
}

/// A body.
#[derive(Deserialize, Serialize)]
struct Toy {
    name: String,
}

/// Controller whose parameters have no attributes, or some.
#[injectable]
struct ToysController;

#[controller("cats/:cat_id/toys")]
impl ToysController {
    /// Reads the path of the controller and the query.
    #[get]
    fn find_all(&self, cat_id: u8, filter: Filter) -> String {
        format!("{cat_id} {}", filter.page)
    }

    /// Reads both paths, in another order, and the body.
    #[put(":type")]
    fn update(&self, mut toy: Toy, r#type: String, cat_id: u8) -> Toy {
        toy.name = format!("{} {type} {cat_id}", toy.name, type = r#type);
        toy
    }

    /// Has an attribute on one parameter.
    #[post]
    fn create(&self, cat_id: u8, toy: Toy, #[query("notify")] notify: bool) -> String {
        format!("{cat_id} {} {notify}", toy.name)
    }

    /// Reads the parameter of the path under another name.
    #[delete("parts/*rest")]
    fn remove(&self, #[param("cat_id")] cat: u8, rest: String, filter: Filter) -> String {
        format!("{cat} {rest} {}", filter.page)
    }
}

/// Lists the controller.
#[module(controllers = [ToysController])]
struct ToysModule;

/// Sends a request with a body and returns status and body.
async fn call(http: &Router, method: Method, path: &str, body: &str) -> (StatusCode, String) {
    let (status, _, body) = send(http, request(method.as_str(), path, body, &[])).await;
    (status, body)
}

/// PI2, PI3: path parameters are found by name, also in the path of the controller, and explicit attributes stay.
#[tokio::test]
async fn pi_parameters_without_attributes() {
    let http = service::<ToysModule>().await;
    let toy = r#"{"name":"ball"}"#;
    for (method, path, body, status, expected) in [
        (
            Method::GET,
            "/cats/3/toys?page=2",
            "",
            StatusCode::OK,
            "3 2",
        ),
        (
            Method::PUT,
            "/cats/3/toys/red",
            toy,
            StatusCode::OK,
            r#"{"name":"ball red 3"}"#,
        ),
        (
            Method::POST,
            "/cats/3/toys?notify=true",
            toy,
            StatusCode::CREATED,
            "3 ball true",
        ),
        (
            Method::DELETE,
            "/cats/3/toys/parts/a/b?page=1",
            "",
            StatusCode::OK,
            "3 a/b 1",
        ),
    ] {
        let answer = call(&http, method.clone(), path, body).await;
        assert_eq!(answer, (status, expected.to_owned()), "{method} {path}");
    }
    let (status, _) = call(&http, Method::GET, "/cats/tom/toys?page=2", "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// Guard that lets in only public routes.
#[injectable]
struct PublicGuard {
    reflector: Reflector,
}

impl CanActivate for PublicGuard {
    /// Allows a route with the label `public`.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let label = self.reflector.get(&LABEL, ctx.get_handler());
        Ok(label == Some(&"public"))
    }
}

/// Controller with one public route.
#[injectable]
struct DoorsController;

#[controller("doors")]
impl DoorsController {
    /// Is public.
    #[get("open")]
    #[apply(label("public"))]
    fn open(&self) {}

    /// Is not.
    #[get("closed")]
    fn closed(&self) {}
}

/// Protects all routes.
#[module(controllers = [DoorsController], providers = [{ provide: APP_GUARD, use_class: PublicGuard }])]
struct DoorsModule;

/// CD2-d: a global guard reads the metadata of a decorator.
#[tokio::test]
async fn cd2_d_global_guard_reads_decorators() {
    let http = service::<DoorsModule>().await;
    assert_eq!(get(&http, "/doors/open").await.0, StatusCode::OK);
    assert_eq!(get(&http, "/doors/closed").await.0, StatusCode::FORBIDDEN);
}

/// Controller with one path twice.
#[injectable]
struct TwiceController;

#[controller("twice")]
impl TwiceController {
    /// Answers every method.
    #[all("x")]
    fn first(&self) {}

    /// Does so too.
    #[all("x")]
    fn second(&self) {}
}

/// Lists the controller.
#[module(controllers = [TwiceController])]
struct TwiceModule;

/// SM1-d: two `#[all]` routes on one path fail `init`.
#[tokio::test]
async fn sm1_d_duplicate_all() {
    let mut app = Factory::create::<TwiceModule>().await.unwrap();
    let error = app.init().await.unwrap_err();
    assert_eq!(error.to_string(), "route ALL /twice/x is declared twice");
}

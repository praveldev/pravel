//! The 0.1 scenarios of rules R, A and X with macro controllers.
//!
//! The expected values are those of `routing.rs` and `arguments.rs`, where the NestJS sources are listed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use http_body_util::{
    BodyExt,
    channel::{Channel, Sender},
};
use pravel::{Body, Bytes, HttpResponse, MetadataTarget, ParamSource, RoutePipes, prelude::*};
use pravel_parity::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower::ServiceExt;

/// Defines a module `$module` whose controller has the given path and one GET route per entry.
/// Every route returns its first path parameter.
macro_rules! paths {
    ($module:ident, $controller:ident, $class:literal, [$($name:ident: $path:literal $parameter:literal),+]) => {
        /// Controller declared by `paths!`.
        #[injectable]
        struct $controller;

        #[controller($class)]
        impl $controller {
            $(
                /// Returns the parameter.
                #[get($path)]
                fn $name(&self, #[param($parameter)] value: String) -> String {
                    value
                }
            )+
        }

        /// Module declared by `paths!`.
        #[module(controllers = [$controller])]
        struct $module;
    };
}

paths!(PlainModule, PlainController, "cats", [one: ":id" "id"]);
paths!(LeadingModule, LeadingController, "/cats", [one: "/:id" "id"]);
paths!(TrailingModule, TrailingController, "cats/", [one: ":id/" "id"]);
paths!(BothModule, BothController, "/cats/", [one: "/:id/" "id"]);

/// Checks that `/api/cats/1` is served, with and without a trailing slash.
async fn assert_joined<M: Module>(prefix: &str) {
    let mut app = launch::<M>().await;
    app.set_global_prefix(prefix);
    let router = start(&mut app).await;
    for uri in ["/api/cats/1", "/api/cats/1/"] {
        let answer = call("GET", uri).send(&router).await;
        assert_eq!(answer.plain(), (200, "1"), "{prefix} {uri}");
    }
}

/// R1: prefix, controller and route paths join with single slashes, and a trailing slash also matches.
#[tokio::test]
async fn r1_a_joined_paths_macro() {
    assert_joined::<PlainModule>("api").await;
    assert_joined::<LeadingModule>("/api").await;
    assert_joined::<TrailingModule>("api/").await;
    assert_joined::<BothModule>("/api/").await;
}

/// Routes with different statuses and replies.
struct RepliesController {
    frames: Arc<Frames>,
}

/// Both ends of a streamed body, each taken once.
struct Frames {
    sender: Mutex<Option<Sender<Bytes>>>,
    body: Mutex<Option<Channel<Bytes>>>,
}

#[injectable]
impl Frames {
    /// Creates a body with room for one frame.
    fn new() -> Self {
        let (sender, body) = Channel::new(1);
        Self {
            sender: Mutex::new(Some(sender)),
            body: Mutex::new(Some(body)),
        }
    }
}

#[controller]
impl RepliesController {
    /// Creates the controller.
    fn new(frames: Arc<Frames>) -> Self {
        Self { frames }
    }

    /// Status of a POST.
    #[post("default")]
    fn default_post(&self) -> &'static str {
        "x"
    }

    /// Status of a GET.
    #[get("default")]
    fn default_get(&self) -> &'static str {
        "x"
    }

    /// Status of the attribute.
    #[get("code")]
    #[http_code(StatusCode::NO_CONTENT)]
    fn code(&self) -> &'static str {
        "x"
    }

    /// Status of the reply.
    #[get("reply")]
    #[http_code(StatusCode::NO_CONTENT)]
    fn reply(&self) -> Reply {
        Reply::data("x").with_status(StatusCode::ACCEPTED)
    }

    /// An object.
    #[get("object")]
    fn object(&self) -> Value {
        json!({ "a": 1 })
    }

    /// A text.
    #[get("string")]
    fn string(&self) -> &'static str {
        "say \"hi\""
    }

    /// A number.
    #[get("number")]
    fn number(&self) -> f64 {
        1.5
    }

    /// Nothing.
    #[get("unit")]
    fn unit(&self) {}

    /// A missing value.
    #[get("none")]
    fn none(&self) -> Option<u8> {
        None
    }

    /// A complete response with a streamed body. Fails when it is called twice.
    #[get("stream")]
    async fn stream(&self) -> Result<Reply> {
        let body = self.frames.body.lock().unwrap().take();
        let body = body.ok_or_else(GoneException::default)?;
        let body = Body::new(body);
        let mut response = HttpResponse::new(body);
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
        let header = HeaderValue::from_static("yes");
        response.headers_mut().insert("x-stream", header);
        Ok(Reply::http(response))
    }
}

/// Serves [`RepliesController`].
#[module(controllers = [RepliesController], providers = [Frames], exports = [Frames])]
struct RepliesModule;

/// R2: POST defaults to 201 and GET to 200; `#[http_code]` overrides that; the reply's status wins over both.
#[tokio::test]
async fn r2_a_success_status_macro() {
    let router = serve::<RepliesModule>().await;
    for (method, path, status) in [
        ("POST", "/default", 201),
        ("GET", "/default", 200),
        ("GET", "/code", 204),
        ("GET", "/reply", 202),
    ] {
        let answer = call(method, path).send(&router).await;
        assert_eq!(answer.status, status, "{method} {path}");
    }
}

paths!(SamePathModule, SamePathController, "", [first: "a/:id" "id", second: "a/:id" "id"]);
paths!(SameShapeModule, SameShapeController, "", [first: "a/:id" "id", second: "a/:name" "name"]);

/// R3: the same method and path twice is an error at startup, even when parameter names differ.
#[tokio::test]
async fn r3_a_duplicate_route_macro() {
    let same_path = launch::<SamePathModule>().await.init().await;
    let same_shape = launch::<SameShapeModule>().await.init().await;
    for result in [same_path, same_shape] {
        assert!(
            matches!(&result, Err(AppError::DuplicateRoute { method, .. }) if method == "GET"),
            "{result:?}"
        );
    }
}

paths!(UnknownModule, UnknownController, "cats", [find_one: ":id" "ide"]);
paths!(OnClassModule, OnClassController, "prefix/:ide", [find_one: ":id" "ide"]);

/// Source that reads the path parameter `ide` without listing it.
struct Unlisted;

impl ParamSource for Unlisted {
    type Output = bool;

    /// Reports whether the parameter exists.
    async fn resolve(&self, ctx: &ExecutionContext, _: RoutePipes<'_>) -> Result<bool> {
        let request = ctx.switch_to_http()?.get_request();
        Ok(request.param("ide").is_some())
    }
}

/// Uses [`Unlisted`].
#[injectable]
struct UnlistedController;

#[controller("cats")]
impl UnlistedController {
    /// Returns whether the parameter exists.
    #[get(":id")]
    fn find_one(&self, #[custom(Unlisted)] found: bool) -> bool {
        found
    }
}

/// Serves [`UnlistedController`].
#[module(controllers = [UnlistedController])]
struct UnlistedModule;

/// R3.3: reading a path parameter that the full path does not define is an error at startup.
#[tokio::test]
async fn r3_e_unknown_parameter_macro() {
    launch::<OnClassModule>().await.init().await.unwrap();
    launch::<UnlistedModule>().await.init().await.unwrap();
    let reason =
        "handler `find_one` reads the path parameter `ide`, which the path does not define";
    let result = launch::<UnknownModule>().await.init().await;
    assert!(
        matches!(&result, Err(AppError::InvalidRoute { reason: actual, .. }) if actual == reason),
        "{result:?}"
    );
}

/// R7: body and content type depend on the JSON type of the value.
#[tokio::test]
async fn r7_a_reply_types_macro() {
    let router = serve::<RepliesModule>().await;
    let json = Some("application/json; charset=utf-8");
    let html = Some("text/html; charset=utf-8");
    for (path, content_type, body) in [
        ("/object", json, r#"{"a":1}"#),
        ("/string", html, "say \"hi\""),
        ("/number", html, "1.5"),
        ("/unit", None, ""),
        ("/none", None, ""),
    ] {
        let answer = call("GET", path).send(&router).await;
        assert_eq!(answer.plain(), (200, body), "{path}");
        assert_eq!(answer.content_type.as_deref(), content_type, "{path}");
    }
}

/// R7: a complete response keeps status, headers and streaming: the first chunk arrives before the second exists.
#[tokio::test]
async fn r7_b_streamed_response_macro() {
    let mut app = launch::<RepliesModule>().await;
    let router = start(&mut app).await;
    let mut sender = app.get::<Frames>().sender.lock().unwrap().take().unwrap();
    let request = call("GET", "/stream").build();
    let mut response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 206);
    assert_eq!(response.headers()["x-stream"], "yes");

    sender.send_data("one".into()).await.unwrap();
    let frame = within("first chunk", response.frame()).await;
    assert_eq!(frame.unwrap().unwrap().into_data().unwrap(), "one");
    sender.send_data("two".into()).await.unwrap();
    drop(sender);
    let rest = response.into_body().collect().await.unwrap();
    assert_eq!(rest.to_bytes(), "two");
}

/// Roles of a route or a controller.
static ROLES: MetadataKey<Vec<&'static str>> = MetadataKey::new("roles");

/// Second key of the same route.
static LABEL: MetadataKey<&'static str> = MetadataKey::new("label");

/// Reads metadata and names.
#[injectable]
struct CatsController;

#[controller("a")]
#[set_metadata(ROLES, vec!["admin", "owner"])]
impl CatsController {
    /// Returns what the reflector finds, with the handler before the class.
    #[get("metadata")]
    #[set_metadata(ROLES, vec!["reader"])]
    #[set_metadata(LABEL, "metadata")]
    fn metadata(&self, #[context] ctx: ExecutionContext) -> Value {
        let targets: [&dyn MetadataTarget; 2] = [ctx.get_handler(), ctx.get_class()];
        json!([
            Reflector.get_all_and_override(&ROLES, &targets),
            Reflector.get_all_and_merge(&ROLES, &targets),
            Reflector.get(&LABEL, ctx.get_handler()),
            Reflector.get(&LABEL, ctx.get_class()),
        ])
    }

    /// Returns the names seen in the context.
    #[get("names")]
    async fn find_one(self: Arc<Self>, #[context] ctx: ExecutionContext) -> [String; 2] {
        [ctx.get_handler().name(), ctx.get_class().name()].map(str::to_owned)
    }
}

/// Serves [`CatsController`].
#[module(controllers = [CatsController])]
struct CatsModule;

/// X1 and K7-a: with handler before class, override takes the handler's value and merge concatenates both. A second
/// key on the method is independent.
#[tokio::test]
async fn x1_a_k7_a_reflector_macro() {
    let router = serve::<CatsModule>().await;
    let answer = call("GET", "/a/metadata").send(&router).await;
    let expected = json!([["reader"], ["reader", "admin", "owner"], "metadata", null]);
    assert_eq!(answer.json(), (200, expected));
}

/// X1 and K4-a: handler and controller are named after the method and the type.
#[tokio::test]
async fn x1_c_k4_a_names_macro() {
    let router = serve::<CatsModule>().await;
    let answer = call("GET", "/a/names").send(&router).await;
    assert_eq!(answer.json(), (200, json!(["find_one", "CatsController"])));
}

/// Query with a number.
#[derive(Serialize, Deserialize)]
struct Page {
    page: u32,
}

/// Body with a required field.
#[derive(Serialize, Deserialize)]
struct CreateCat {
    name: String,
}

/// Returns its arguments.
#[injectable]
struct EchoController;

#[controller("a")]
impl EchoController {
    /// Returns the query.
    #[get]
    fn query(&self, #[query] page: Page) -> Page {
        page
    }

    /// Returns the body.
    #[post]
    fn body(&self, #[body] cat: CreateCat) -> CreateCat {
        cat
    }

    /// Returns a field of the body, then the whole body.
    #[post("both")]
    fn both(&self, #[body("name")] name: Value, #[body] body: Value) -> Value {
        json!([name, body])
    }
}

/// Serves [`EchoController`].
#[module(controllers = [EchoController])]
struct EchoModule;

/// A1: query text is converted to the DTO's number type.
#[tokio::test]
async fn a1_b_typed_query_macro() {
    let router = serve::<EchoModule>().await;
    let answer = call("GET", "/a?page=2").send(&router).await;
    assert_eq!(answer.json(), (200, json!({ "page": 2 })));
}

/// A1: a body is deserialized into the DTO; a missing field or bad syntax gives 400.
#[tokio::test]
async fn a1_c_typed_body_macro() {
    let router = serve::<EchoModule>().await;
    let valid = call("POST", "/a").json(r#"{"name":"Tom"}"#);
    let answer = valid.send(&router).await;
    assert_eq!(answer.json(), (201, json!({ "name": "Tom" })));
    for text in ["{}", "{"] {
        let answer = call("POST", "/a").json(text).send(&router).await;
        assert_eq!(answer.status, 400, "{text}");
    }
}

/// A1: one handler can read both a field and the whole body.
#[tokio::test]
async fn a1_f_body_and_field_macro() {
    let router = serve::<EchoModule>().await;
    let answer = call("POST", "/a/both").json(r#"{"name":"Tom"}"#);
    let answer = answer.send(&router).await;
    assert_eq!(answer.json(), (201, json!(["Tom", { "name": "Tom" }])));
}

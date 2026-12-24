//! Paths, statuses and replies: rules R1 to R7.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/router/router-explorer.ts`,
//! `packages/core/router/router-response-controller.ts` and
//! `packages/platform-express/adapters/express-adapter.ts` (`reply`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use http_body_util::{BodyExt, channel::Channel};
use pravel::{Body, Bytes, HttpResponse, ParamSource, Route, RoutePipes, prelude::*};
use pravel_parity::*;
use serde::Serialize;
use serde_json::json;
use tower::ServiceExt;

/// Finishes a route by a handler answering with a text.
fn text(route: RouteBuilder<()>, text: &'static str) -> Route<TestController> {
    route.handler(move |_: Arc<TestController>| async move { Ok::<_, Exception>(text) })
}

/// Finishes a route by a handler answering with a clone of `value`.
fn value<T: Serialize + Clone + Send + Sync + 'static>(
    route: RouteBuilder<()>,
    value: T,
) -> Route<TestController> {
    route.handler(move |_: Arc<TestController>| {
        let value = value.clone();
        async move { Ok::<_, Exception>(value) }
    })
}

/// Finishes a route by a handler answering with the path parameter `name`.
fn echo(route: RouteBuilder<()>, name: &'static str) -> Route<TestController> {
    let route = route.params((param(name),));
    route.handler(|_: Arc<TestController>, value: Value| async { Ok::<_, Exception>(value) })
}

/// R1: prefix, controller and route paths join with single slashes, and a trailing slash also matches.
#[tokio::test]
async fn r1_a_joined_paths() {
    for (prefix, class, path) in [
        ("api", "cats", ":id"),
        ("/api", "/cats", "/:id"),
        ("api/", "cats/", ":id/"),
        ("/api/", "/cats/", "/:id/"),
    ] {
        let controller = ControllerBuilder::new(class).route(echo(RouteBuilder::get(path), "id"));
        let mut app = app(controller).await;
        app.set_global_prefix(prefix);
        let router = start(&mut app).await;
        for uri in ["/api/cats/1", "/api/cats/1/"] {
            let answer = call("GET", uri).send(&router).await;
            assert_eq!(answer.plain(), (200, "1"), "{prefix} {class} {path} {uri}");
        }
    }
}

/// R1: with a prefix, the path without it is unknown.
#[tokio::test]
async fn r1_b_missing_prefix() {
    let controller = ControllerBuilder::new("cats").route(echo(RouteBuilder::get(":id"), "id"));
    let mut app = app(controller).await;
    app.set_global_prefix("api");
    let answer = call("GET", "/cats/1").send(&start(&mut app).await).await;
    assert_eq!(answer.status, 404);
}

/// R2: POST defaults to 201 and GET to 200; `http_code` overrides that; the reply's status wins over both.
#[tokio::test]
async fn r2_a_success_status() {
    let accepted = RouteBuilder::get("reply")
        .http_code(StatusCode::NO_CONTENT)
        .handler(|_: Arc<TestController>| async {
            Ok::<_, Exception>(Reply::data("x").with_status(StatusCode::ACCEPTED))
        });
    let no_content = RouteBuilder::get("code").http_code(StatusCode::NO_CONTENT);
    let controller = ControllerBuilder::new("")
        .route(text(RouteBuilder::post("default"), "x"))
        .route(text(RouteBuilder::get("default"), "x"))
        .route(text(no_content, "x"))
        .route(accepted);
    let router = router(controller).await;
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

/// Returns the error of `init` for a controller with the given GET paths.
async fn init_error(paths: &[&str]) -> AppError {
    let controller = paths
        .iter()
        .fold(ControllerBuilder::new(""), |controller, path| {
            controller.route(text(RouteBuilder::get(path), "x"))
        });
    app(controller).await.init().await.unwrap_err()
}

/// R3: the same method and path twice is an error at startup, even when parameter names differ.
#[tokio::test]
async fn r3_a_duplicate_route() {
    for paths in [["a", "a"], ["a/:id", "a/:name"]] {
        let error = init_error(&paths).await;
        assert!(
            matches!(&error, AppError::DuplicateRoute { method, .. } if method == "GET"),
            "{error:?}"
        );
    }
}

/// R3: two methods can use different parameter names on one path.
#[tokio::test]
async fn r3_b_parameter_names_per_method() {
    let controller = ControllerBuilder::new("a")
        .route(echo(RouteBuilder::get(":id"), "id"))
        .route(echo(RouteBuilder::post(":name"), "name"));
    let router = router(controller).await;
    let get = call("GET", "/a/1").send(&router).await;
    assert_eq!(get.plain(), (200, "1"));
    let post = call("POST", "/a/tom").send(&router).await;
    assert_eq!(post.plain(), (201, "tom"));
}

/// R3: a malformed path is an error at startup, not a panic.
#[tokio::test]
async fn r3_c_malformed_path() {
    let error = init_error(&["cats/:"]).await;
    assert!(
        matches!(&error, AppError::InvalidRoute { path, .. } if path == "/cats/:"),
        "{error:?}"
    );
}

/// R3.1: repeated names, a wildcard in the middle and reserved characters are invalid.
#[tokio::test]
async fn r3_d_invalid_paths() {
    for path in [":a/:a", "*rest/x", "a:b", "{id}"] {
        let error = init_error(&[path]).await;
        assert!(
            matches!(error, AppError::InvalidRoute { .. }),
            "{path}: {error:?}"
        );
    }
}

/// Argument reading `:ide` without listing it in `path_params`.
struct Unlisted;

impl ParamSource for Unlisted {
    type Output = bool;

    /// Reports whether the parameter exists.
    async fn resolve(&self, ctx: &ExecutionContext, _: RoutePipes<'_>) -> Result<bool> {
        let request = ctx.switch_to_http()?.get_request();
        Ok(request.param("ide").is_some())
    }
}

/// R3.3: reading a path parameter that the full path does not define is an error at startup. Parameters of
/// the controller path count, and a custom source that lists none is not checked.
/// Known difference: NestJS passes `undefined`.
#[tokio::test]
async fn r3_e_unknown_parameter() {
    let route = || RouteBuilder::get(":id").name("find_one");
    let missing = ControllerBuilder::new("cats").route(echo(route(), "ide"));
    let on_class = ControllerBuilder::new("prefix/:ide").route(echo(route(), "ide"));
    let custom = route()
        .params((Unlisted,))
        .handler(|_: Arc<TestController>, found: bool| async move { Ok::<_, Exception>(found) });
    let custom = ControllerBuilder::new("cats").route(custom);
    app(on_class).await.init().await.unwrap();
    app(custom).await.init().await.unwrap();

    let reason =
        "handler `find_one` reads the path parameter `ide`, which the path does not define";
    let result = app(missing).await.init().await;
    assert!(
        matches!(&result, Err(AppError::InvalidRoute { reason: actual, .. }) if actual == reason),
        "{result:?}"
    );
}

/// R3.2: literal segments are percent-encoded at startup, so requests, which arrive encoded, match them.
#[tokio::test]
async fn r3_f_encoded_paths() {
    let controller = ControllerBuilder::new("").route(text(RouteBuilder::get("café"), "x"));
    let router = router(controller).await;
    let served = call("GET", "/caf%C3%A9").send(&router).await.status;
    let twice = ControllerBuilder::new("")
        .route(text(RouteBuilder::get("café"), "x"))
        .route(text(RouteBuilder::get("caf%c3%a9"), "x"));
    let twice = app(twice).await.init().await;
    let malformed = ControllerBuilder::new("").route(text(RouteBuilder::get("a%b"), "x"));
    let malformed = app(malformed).await.init().await;
    assert!(
        served == 200
            && matches!(twice, Err(AppError::DuplicateRoute { .. }))
            && matches!(malformed, Err(AppError::InvalidRoute { .. })),
        "served: {served}, declared twice: {twice:?}, malformed: {malformed:?}"
    );
}

/// R4: a static path wins over a parameter, whatever the declaration order.
/// Known difference: Express uses the declaration order.
#[tokio::test]
async fn r4_a_static_before_parameter() {
    let controller = ControllerBuilder::new("")
        .route(echo(RouteBuilder::get(":id"), "id"))
        .route(text(RouteBuilder::get("me"), "static"));
    let router = router(controller).await;
    assert_eq!(call("GET", "/me").send(&router).await.text(), "static");
    assert_eq!(call("GET", "/you").send(&router).await.text(), "you");
}

/// R5: an unknown method on a known path is 404, and HEAD is served by GET without a body.
#[tokio::test]
async fn r5_a_other_methods() {
    let controller = ControllerBuilder::new("").route(text(RouteBuilder::get("a"), "x"));
    let router = router(controller).await;
    let body = json!({ "message": "Cannot POST /a", "error": "Not Found", "statusCode": 404 });
    let post = call("POST", "/a").send(&router).await;
    assert_eq!(post.json(), (404, body));
    let head = call("HEAD", "/a").send(&router).await;
    assert_eq!(head.plain(), (200, ""));
}

/// R6: guards run before the body is read, so a denied request with malformed JSON is 403.
/// Known difference: NestJS parses the body before the guards and answers 400.
#[tokio::test]
async fn r6_a_guard_before_body() {
    let route = RouteBuilder::post("a")
        .use_guards(guard(|_| Ok(false)))
        .params((body(),))
        .handler(|_: Arc<TestController>, body: Value| async { Ok::<_, Exception>(body) });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let answer = call("POST", "/a").json("{").send(&router).await;
    assert_eq!(answer.status, 403);
}

/// R7: body and content type depend on the JSON type of the value, as in Express.
#[tokio::test]
async fn r7_a_reply_types() {
    let controller = ControllerBuilder::new("")
        .route(value(RouteBuilder::get("object"), json!({ "a": 1 })))
        .route(value(RouteBuilder::get("string"), "say \"hi\""))
        .route(value(RouteBuilder::get("number"), 1.5))
        .route(value(RouteBuilder::get("unit"), ()))
        .route(value(RouteBuilder::get("none"), None::<u8>));
    let router = router(controller).await;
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

/// R7: a complete response keeps status, headers and streaming: the first chunk arrives before the
/// second one exists. `Channel` can lose its last frame when the sender lives on another thread; here
/// everything runs on one.
#[tokio::test]
async fn r7_b_streamed_response() {
    let (mut sender, body) = Channel::<Bytes>::new(1);
    let body = std::sync::Mutex::new(Some(body));
    let route = RouteBuilder::get("a").handler(move |_: Arc<TestController>| {
        let body = body.lock().unwrap().take().unwrap();
        async move {
            let body = Body::new(body);
            let mut response = HttpResponse::new(body);
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            let header = HeaderValue::from_static("yes");
            response.headers_mut().insert("x-stream", header);
            Ok::<_, Exception>(Reply::http(response))
        }
    });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let mut response = router.oneshot(call("GET", "/a").build()).await.unwrap();
    assert_eq!(response.status(), 206);
    assert_eq!(response.headers()["x-stream"], "yes");
    assert!(!response.headers().contains_key("content-type"));

    sender.send_data("one".into()).await.unwrap();
    let frame = within("first chunk", response.frame()).await;
    assert_eq!(frame.unwrap().unwrap().into_data().unwrap(), "one");
    sender.send_data("two".into()).await.unwrap();
    drop(sender);
    let rest = response.into_body().collect().await.unwrap();
    assert_eq!(rest.to_bytes(), "two");
}

/// R7: data replies with 204, 205 and 304 have neither body nor content type, even an explicit one.
/// NestJS answers through Express: `expressjs/express`, `lib/response.js` (`send`).
#[tokio::test]
async fn r7_c_statuses_without_body() {
    let mut results = Vec::new();
    for status in [204, 205, 304] {
        let route = RouteBuilder::get("a").handler(move |_: Arc<TestController>| async move {
            let content_type = HeaderValue::from_static("text/csv");
            Ok::<_, Exception>(
                Reply::data("a,b")
                    .with_status(StatusCode::from_u16(status)?)
                    .with_header(HeaderName::from_static("content-type"), content_type),
            )
        });
        let router = router(ControllerBuilder::new("").route(route)).await;
        let answer = call("GET", "/a").send(&router).await;
        let (status, body) = answer.plain();
        results.push((status, body.to_owned(), answer.content_type));
    }
    let expected = [204, 205, 304].map(|status| (status, String::new(), None));
    assert_eq!(results, expected);
}

/// R7 and P7.1: a filter's complete response keeps its own status, not the exception's.
#[tokio::test]
async fn r7_d_filter_with_complete_response() {
    let teapot = filter(|_: &NotFoundException, _| {
        let mut response = HttpResponse::default();
        *response.status_mut() = StatusCode::IM_A_TEAPOT;
        Ok(Reply::http(response))
    });
    let route = RouteBuilder::get("a")
        .use_filters(teapot)
        .handler(|_: Arc<TestController>| async { Err::<(), _>(NotFoundException::default()) });
    let router = router(ControllerBuilder::new("").route(route)).await;
    assert_eq!(call("GET", "/a").send(&router).await.plain(), (418, ""));
}

/// Name of the header under test.
const SET_COOKIE: HeaderName = HeaderName::from_static("set-cookie");

/// Builds an application whose only route, `GET /a`, answers with the reply made by `make`.
async fn answering<F>(controller: ControllerBuilder<TestController>, make: F) -> axum::Router
where
    F: Fn() -> Reply + Send + Sync + 'static,
{
    let route = RouteBuilder::get("a").handler(move |_: Arc<TestController>| {
        let reply = make();
        async { Ok::<_, Exception>(reply) }
    });
    router(controller.route(route)).await
}

/// Returns the cookies set by `GET /a`.
async fn cookies(router: axum::Router) -> Vec<String> {
    let response = router.oneshot(call("GET", "/a").build()).await.unwrap();
    let values = response.headers().get_all(SET_COOKIE).iter();
    values
        .map(|value| value.to_str().unwrap().to_owned())
        .collect()
}

/// Creates a complete response with a text body and one cookie.
fn complete() -> Reply {
    let mut response = Reply::data("stream").into_http(StatusCode::OK).unwrap();
    let cookie = HeaderValue::from_static("own=0");
    response.headers_mut().insert(SET_COOKIE, cookie);
    Reply::http(response)
}

/// P4: a mapping interceptor can tell data from a complete response with `is_data`, and leave the latter alone.
#[tokio::test]
async fn p4_f_mapping_skips_complete_responses() {
    let wrap = || {
        interceptor(|_, next| {
            Box::pin(async move {
                let reply = next.handle().await?;
                match reply.is_data() {
                    true => reply.map_data(|data| json!({ "data": data })),
                    false => Ok(reply),
                }
            })
        })
    };
    let controller = || ControllerBuilder::new("").use_interceptors(wrap());
    let data = answering(controller(), || Reply::data(1)).await;
    let answer = call("GET", "/a").send(&data).await;
    assert_eq!(answer.json(), (200, json!({ "data": 1 })));
    let stream = answering(controller(), complete).await;
    let answer = call("GET", "/a").send(&stream).await;
    assert_eq!(answer.plain(), (200, "stream"));
}

/// R7: appended headers keep earlier values.
#[tokio::test]
async fn r7_e_appended_cookies() {
    let router = answering(ControllerBuilder::new(""), || {
        Reply::data("x")
            .append_header(SET_COOKIE, HeaderValue::from_static("a=1"))
            .append_header(SET_COOKIE, HeaderValue::from_static("b=2"))
    });
    assert_eq!(cookies(router.await).await, ["a=1", "b=2"]);
}

/// R7: on a complete response, `append_header` keeps its own headers and `with_header` replaces them.
#[tokio::test]
async fn r7_f_headers_of_complete_response() {
    let appended = || complete().append_header(SET_COOKIE, HeaderValue::from_static("a=1"));
    let router = answering(ControllerBuilder::new(""), appended).await;
    assert_eq!(cookies(router).await, ["own=0", "a=1"]);
    let replaced = move || appended().with_header(SET_COOKIE, HeaderValue::from_static("b=2"));
    let router = answering(ControllerBuilder::new(""), replaced).await;
    assert_eq!(cookies(router).await, ["b=2"]);
}

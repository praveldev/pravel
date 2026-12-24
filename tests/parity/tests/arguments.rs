//! Handler arguments, request extensions and metadata: scenarios A1 and X1.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/common/pipes/parse-int.pipe.ts` and
//! `packages/core/services/reflector.service.ts`. Body parsing is that of `expressjs/body-parser`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use axum::Router;
use pravel::{MetadataTarget, ParamSource, ParamSources, prelude::*};
use pravel_parity::*;
use serde::{Deserialize as Dto, Serialize};
use serde_json::json;
use tokio::sync::Barrier;

/// Builds an application with one route whose handler returns its only argument.
async fn echo<P, T>(route: RouteBuilder<P>) -> Router
where
    P: ParamSources<Output = (T,)>,
    T: Serialize + Send + 'static,
{
    let route =
        route.handler(|_: Arc<TestController>, value: T| async { Ok::<_, Exception>(value) });
    router(ControllerBuilder::new("").route(route)).await
}

/// Declares a POST route on `/a` with one argument.
fn post<P: ParamSource>(argument: P) -> RouteBuilder<(P,)> {
    RouteBuilder::post("a").params((argument,))
}

/// A1: `ParseIntPipe` accepts what `/^-?\d+$/` accepts. Known difference: overflow is rejected here, while
/// NestJS returns an inexact number.
#[tokio::test]
async fn a1_a_parse_int() {
    let route = RouteBuilder::get("a").params((query("id").pipe(ParseIntPipe),));
    let router = echo(route).await;
    for (text, value) in [("42", "42"), ("-7", "-7")] {
        let answer = call("GET", format!("/a?id={text}")).send(&router).await;
        assert_eq!(answer.plain(), (200, value));
    }
    let body = json!({
        "message": "Validation failed (numeric string is expected)",
        "error": "Bad Request",
        "statusCode": 400,
    });
    for text in ["3.14", "%2B5", "1e3", "abc", "", "9223372036854775808"] {
        let answer = call("GET", format!("/a?id={text}")).send(&router).await;
        assert_eq!(answer.json(), (400, body.clone()), "{text:?}");
    }
}

/// Query of a list request.
#[derive(Dto, Serialize)]
struct Page {
    page: u32,
}

/// Body of a creation request.
#[derive(Dto, Serialize)]
struct CreateCat {
    name: String,
}

/// A1: query text is converted to the DTO's number type.
#[tokio::test]
async fn a1_b_typed_query() {
    let router = echo(RouteBuilder::get("a").params((query_all().to::<Page>(),))).await;
    let answer = call("GET", "/a?page=2").send(&router).await;
    assert_eq!(answer.json(), (200, json!({ "page": 2 })));
}

/// A1: a body is deserialized into the DTO; a missing field or bad syntax gives 400.
#[tokio::test]
async fn a1_c_typed_body() {
    let router = echo(post(body().to::<CreateCat>())).await;
    let valid = call("POST", "/a").json(r#"{"name":"Tom"}"#);
    let answer = valid.send(&router).await;
    assert_eq!(answer.json(), (201, json!({ "name": "Tom" })));
    for text in ["{}", "{"] {
        let answer = call("POST", "/a").json(text).send(&router).await;
        assert_eq!(answer.status, 400, "{text}");
    }
}

/// A1: a body over the limit gives 413; one exactly at the limit is accepted.
#[tokio::test]
async fn a1_d_body_limit() {
    let route = post(body())
        .handler(|_: Arc<TestController>, body: Value| async { Ok::<_, Exception>(body) });
    let mut app = app(ControllerBuilder::new("").route(route)).await;
    app.set_body_limit(16);
    let router = start(&mut app).await;
    let json = |length: usize| format!("[\"{}\"]", "x".repeat(length - 4));
    let exact = call("POST", "/a").json(json(16)).send(&router).await;
    assert_eq!(exact.status, 201);
    let over = call("POST", "/a").json(json(17)).send(&router).await;
    assert_eq!(over.status, 413);
}

/// A1: `body()` rejects content types it cannot parse with 415.
#[tokio::test]
async fn a1_e_unsupported_media_type() {
    let router = echo(post(body())).await;
    let answer = call("POST", "/a")
        .body("text/plain", "x")
        .send(&router)
        .await;
    assert_eq!(answer.status, 415);
}

/// A1: one handler can read both a field and the whole body.
#[tokio::test]
async fn a1_f_body_and_field() {
    let route = RouteBuilder::post("a")
        .params((body_field("name"), body()))
        .handler(
            |_: Arc<TestController>, name: Value, body: Value| async move {
                Ok::<_, Exception>(json!([name, body]))
            },
        );
    let router = router(ControllerBuilder::new("").route(route)).await;
    let answer = call("POST", "/a").json(r#"{"name":"Tom"}"#);
    let answer = answer.send(&router).await;
    assert_eq!(answer.json(), (201, json!(["Tom", { "name": "Tom" }])));
}

/// Caller found by a guard (`request.user`).
#[derive(Clone)]
struct User(String);

/// Creates a guard that stores the `x-user` header as [`User`].
fn authenticate() -> impl CanActivate {
    guard(|ctx| {
        let user = ctx.switch_to_http()?.get_request().headers().get("x-user");
        let user = user.ok_or_else(UnauthorizedException::default)?;
        ctx.set_extension(User(user.to_str()?.to_owned()));
        Ok(true)
    })
}

/// Creates an argument that reads [`User`] (`createParamDecorator`).
fn current_user() -> impl ParamSource<Output = String> {
    custom_typed(|ctx| {
        let user: Option<User> = ctx.extension();
        Ok(user.ok_or_else(UnauthorizedException::default)?.0)
    })
}

/// A1: a value stored by a guard is visible to a custom argument.
#[tokio::test]
async fn a1_g_extension_from_guard() {
    let route = RouteBuilder::get("a").use_guards(authenticate());
    let router = echo(route.params((current_user(),))).await;
    let answer = call("GET", "/a").header("x-user", "tom");
    assert_eq!(answer.send(&router).await.plain(), (200, "tom"));
}

/// A1: a request extension inserted by a Tower layer is visible through the context.
#[tokio::test]
async fn a1_h_extension_from_layer() {
    let route = RouteBuilder::get("a")
        .params((custom_typed(|ctx| Ok(ctx.extension::<u8>())),))
        .handler(
            |_: Arc<TestController>, value: Option<u8>| async move { Ok::<_, Exception>(value) },
        );
    let mut app = app(ControllerBuilder::new("").route(route)).await;
    let adapter = app.get_http_adapter_mut().unwrap();
    adapter.map_router(|router| router.layer(axum::Extension(7_u8)));
    let answer = call("GET", "/a").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (200, "7"));
}

/// A1 (rule B2): a JSON body must be an object or an array; whitespace before it is allowed.
/// NestJS uses body-parser with `strict: true` (`expressjs/body-parser`, `lib/types/json.js`).
#[tokio::test]
async fn a1_i_strict_json_body() {
    let router = echo(post(body())).await;
    let mut statuses = Vec::new();
    for text in ["5", "\"x\"", "true", "null", " \t\r\n[1]"] {
        let answer = call("POST", "/a").json(text).send(&router).await;
        statuses.push((text, answer.status.as_u16()));
    }
    let expected = [
        ("5", 400),
        ("\"x\"", 400),
        ("true", 400),
        ("null", 400),
        (" \t\r\n[1]", 201),
    ];
    assert_eq!(statuses, expected);
}

/// A1-q (rules B1 and B2): a JSON body of whitespace only is rejected; an empty JSON or urlencoded body is `{}`;
/// an empty body without a content type is `Null`. NestJS 12.7.4 (body-parser) leaves `req.body` as `{}` for
/// the two content types it parses.
#[tokio::test]
async fn a1_q_blank_json_body() {
    let route = post(body()).handler(|_: Arc<TestController>, body: Value| async move {
        Ok::<_, Exception>(json!({ "body": body }))
    });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let blank = call("POST", "/a").json(" \r\n\t").send(&router).await;
    let (status, error) = blank.json();
    let message = "the JSON body must be an object or an array";
    assert_eq!((status, &error["message"]), (400, &json!(message)));
    let empty = call("POST", "/a").json("").send(&router).await;
    assert_eq!(empty.json(), (201, json!({ "body": {} })));
    let form = call("POST", "/a")
        .body("application/x-www-form-urlencoded", "")
        .send(&router)
        .await;
    assert_eq!(form.json(), (201, json!({ "body": {} })));
    let none = call("POST", "/a").send(&router).await;
    assert_eq!(none.json(), (201, json!({ "body": null })));
}

/// A1-j2 (rule in the first-value header list): repeated `etag`, `expires`, `last-modified`, `location`,
/// `retry-after`, `server` and `age` headers give the first value, as Node.js does (`message.headers`).
#[tokio::test]
async fn a1_j2_repeated_headers_first_value() {
    const NAMES: [&str; 7] = [
        "etag",
        "expires",
        "last-modified",
        "location",
        "retry-after",
        "server",
        "age",
    ];
    let route = RouteBuilder::get("a")
        .params((
            header("etag"),
            header("expires"),
            header("last-modified"),
            header("location"),
            header("retry-after"),
            header("server"),
            header("age"),
        ))
        .handler(
            |_: Arc<TestController>,
             a: Value,
             b: Value,
             c: Value,
             d: Value,
             e: Value,
             f: Value,
             g: Value| async move { Ok::<_, Exception>(json!([a, b, c, d, e, f, g])) },
        );
    let router = router(ControllerBuilder::new("").route(route)).await;
    let request = NAMES.iter().fold(call("GET", "/a"), |request, name| {
        request
            .header(name, format!("{name}-first"))
            .header(name, format!("{name}-second"))
    });
    let expected: Vec<_> = NAMES.iter().map(|name| format!("{name}-first")).collect();
    assert_eq!(request.send(&router).await.json(), (200, json!(expected)));
}

/// A1: repeated headers are joined or reduced to the first value, by name, as Node.js does
/// (`message.headers` in the Node.js documentation of `http`).
#[tokio::test]
async fn a1_j_repeated_headers() {
    let route = RouteBuilder::get("a")
        .params((header("x-tag"), header("cookie"), header("authorization")))
        .handler(
            |_: Arc<TestController>, tag: Value, cookie: Value, authorization: Value| async move {
                Ok::<_, Exception>(json!([tag, cookie, authorization]))
            },
        );
    let router = router(ControllerBuilder::new("").route(route)).await;
    let answer = call("GET", "/a")
        .header("x-tag", "a")
        .header("x-tag", "b")
        .header("cookie", "a=1")
        .header("cookie", "b=2")
        .header("authorization", "first")
        .header("authorization", "second")
        .send(&router)
        .await;
    assert_eq!(answer.json(), (200, json!(["a, b", "a=1; b=2", "first"])));
}

/// Pipe that appends `"!"` to an array.
struct Append;

impl PipeTransform for Append {
    type Output = Value;

    /// Changes the value in place, then returns it.
    async fn transform(&self, mut value: Value, _: &ArgumentMetadata) -> Result<Value> {
        if let Some(array) = value.as_array_mut() {
            array.push(json!("!"));
        }
        Ok(value)
    }
}

/// A1 and P4.2: pipes get their own copy of a body field, so a repeated `handle()` sees unmodified input.
#[tokio::test]
async fn a1_o_body_fields_are_copies() {
    let log = Log::new();
    let events = log.clone();
    let twice = interceptor(|_, next| {
        Box::pin(async move {
            next.handle().await?;
            next.handle().await
        })
    });
    let route = RouteBuilder::post("a")
        .use_interceptors(twice)
        .params((
            body_field("a").pipe(Append),
            body_field("b"),
            body_field("c"),
        ))
        .handler(
            move |_: Arc<TestController>, a: Value, b: Value, c: Value| {
                events.push(json!([a, b, c]).to_string());
                async { Ok::<_, Exception>(()) }
            },
        );
    let router = router(ControllerBuilder::new("").route(route)).await;
    let request = call("POST", "/a").json(r#"{"a":[1],"b":2,"c":3}"#);
    assert_eq!(request.send(&router).await.status, 201);
    assert_eq!(log.events(), [r#"[[1,"!"],2,3]"#; 2]);
}

/// A1: extensions belong to one request. All requests are inside the handler at the same time, because
/// none passes the barrier before the last one arrives.
#[tokio::test]
async fn a1_p_extensions_of_concurrent_requests() {
    const REQUESTS: usize = 32;
    let barrier = Arc::new(Barrier::new(REQUESTS));
    let route = RouteBuilder::get("a")
        .use_guards(authenticate())
        .params((context(),))
        .handler(move |_: Arc<TestController>, ctx: ExecutionContext| {
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                let user: Option<User> = ctx.extension();
                Ok::<_, Exception>(user.map(|user| user.0))
            }
        });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let requests: Vec<_> = (0..REQUESTS)
        .map(|index| {
            let router = router.clone();
            tokio::spawn(async move {
                let request = call("GET", "/a").header("x-user", format!("user {index}"));
                request.send(&router).await
            })
        })
        .collect();
    for (index, request) in requests.into_iter().enumerate() {
        let answer = within("concurrent request", request).await.unwrap();
        assert_eq!(answer.plain(), (200, format!("user {index}").as_str()));
    }
}

/// Roles allowed to call a route.
static ROLES: MetadataKey<Vec<&'static str>> = MetadataKey::new("roles");

/// Key with the name of [`ROLES`] and another type.
static ROLES_COUNT: MetadataKey<u8> = MetadataKey::new("roles");

/// Calls a route with metadata on handler and class, and returns what `read` finds in the context.
async fn read_metadata<T: Serialize + Send + 'static>(
    read: impl Fn(&ExecutionContext) -> T + Send + Sync + 'static,
) -> Value {
    let route = RouteBuilder::get("a")
        .set_metadata(&ROLES, vec!["reader"])
        .params((custom_typed(move |ctx| Ok(read(ctx))),))
        .handler(|_: Arc<TestController>, value: T| async { Ok::<_, Exception>(value) });
    let controller = ControllerBuilder::new("")
        .set_metadata(&ROLES, vec!["admin", "owner"])
        .set_metadata(&ROLES_COUNT, 2)
        .route(route);
    call("GET", "/a")
        .send(&router(controller).await)
        .await
        .json()
        .1
}

/// X1: with handler before class, override takes the handler's value and merge concatenates both.
#[tokio::test]
async fn x1_a_reflector() {
    let result = read_metadata(|ctx| {
        let targets: [&dyn MetadataTarget; 2] = [ctx.get_handler(), ctx.get_class()];
        let first = Reflector.get_all_and_override(&ROLES, &targets).cloned();
        (first, Reflector.get_all_and_merge(&ROLES, &targets))
    });
    assert_eq!(
        result.await,
        json!([["reader"], ["reader", "admin", "owner"]])
    );
}

/// X1: keys with the same name and different types do not affect each other.
#[tokio::test]
async fn x1_b_keys_are_typed() {
    let result = read_metadata(|ctx| {
        let class = ctx.get_class();
        let roles = Reflector.get(&ROLES, class).cloned();
        (roles, Reflector.get(&ROLES_COUNT, class).copied())
    });
    assert_eq!(result.await, json!([["admin", "owner"], 2]));
}

/// Controller with a named handler method.
struct CatsController;

impl CatsController {
    /// Returns the names seen in the context.
    async fn find_one(self: Arc<Self>, ctx: ExecutionContext) -> Result<[String; 2]> {
        Ok([ctx.get_handler().name(), ctx.get_class().name()].map(str::to_owned))
    }
}

impl Controller for CatsController {
    type Injectables = ();

    /// Declares `GET /a`.
    fn routes((): ()) -> ControllerBuilder<Self> {
        let route = RouteBuilder::get("a").params((context(),));
        ControllerBuilder::new("").route(route.handler(Self::find_one))
    }
}

/// X1: handler and controller are named after the method and the type.
#[tokio::test]
async fn x1_c_names() {
    let setup = Setup::new(|_, module| {
        module.controller(&Arc::new(CatsController), ());
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    let answer = call("GET", "/a").send(&start(&mut app).await).await;
    assert_eq!(answer.json(), (200, json!(["find_one", "CatsController"])));
}

/// Generic controller, which reports the names seen in the context.
struct G<T>(std::marker::PhantomData<fn() -> T>);

impl<T: 'static> G<T> {
    /// Returns the names of the handler and the class.
    async fn find_one(self: Arc<Self>, ctx: ExecutionContext) -> Result<[String; 2]> {
        Ok([ctx.get_handler().name(), ctx.get_class().name()].map(str::to_owned))
    }
}

impl<T: 'static> Controller for G<T> {
    type Injectables = ();

    /// Declares one route for the method and two for closures, one of them named.
    fn routes((): ()) -> ControllerBuilder<Self> {
        let route = |path| RouteBuilder::get(path).params((context(),));
        ControllerBuilder::new("")
            .route(route("method").handler(Self::find_one))
            .route(route("closure").handler(|c: Arc<Self>, ctx| c.find_one(ctx)))
            .route(
                route("named")
                    .name("x")
                    .handler(|c: Arc<Self>, ctx| c.find_one(ctx)),
            )
    }
}

/// Returns the names reported by each route of `G<T>`.
async fn names_of<T: 'static>() -> Vec<Value> {
    let setup = Setup::new(|_, module| {
        module.controller(&Arc::new(G::<T>(std::marker::PhantomData)), ());
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    let router = start(&mut app).await;
    let mut names = Vec::new();
    for path in ["/method", "/closure", "/named"] {
        names.push(call("GET", path).send(&router).await.json().1);
    }
    names
}

/// X1: names have no generic arguments; a closure is `{{closure}}` unless it is given a name.
#[tokio::test]
async fn x1_d_generic_names() {
    let expected = [
        json!(["find_one", "G"]),
        json!(["{{closure}}", "G"]),
        json!(["x", "G"]),
    ];
    let actual = [names_of::<String>().await, names_of::<fn() -> u8>().await];
    assert_eq!(actual, [expected.to_vec(), expected.to_vec()]);
}

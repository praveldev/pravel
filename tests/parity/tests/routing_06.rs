//! Middleware (MW), versioning (VR) and the small routing items (SM1 to SM3) of pravel 0.6, written with the macros
//! and run through the real Axum platform, plus the seams between those features.
//!
//! NestJS 12.7.4 is the reference. Its behaviour was read in the packages under `benches/nestjs/nest/node_modules`
//! and run with small applications (probes `mw1` to `mw4`, `head`, `ver`, `rm`, `dec` of the 0.6 parity round, kept
//! in the scratch directory of that session). Where pravel differs on purpose, the test says which rule of
//! `docs/design/0.6-core-gaps.md` records it; a test marked `#[ignore = "bug: .."]` documents a difference that no
//! rule records.
//!
//! Every test creates its own application and runs on its own thread, so the journal of `record` is its own.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;

use axum::Router;
use pravel::{HttpResponse, Method, ShutdownHandle, prelude::*};
use pravel_parity::*;
use serde_json::json;
use tokio::{net::TcpListener, task::JoinHandle};

// ---------------------------------------------------------------------------------------------------------------
// Components
// ---------------------------------------------------------------------------------------------------------------

/// Middleware that records `mw <NAME> <METHOD> <path>` and continues.
#[derive(Clone, Copy)]
struct Mw<const NAME: char>;

#[injectable]
impl<const NAME: char> Mw<NAME> {
    /// Creates the class.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self
    }
}

impl<const NAME: char> Middleware for Mw<NAME> {
    /// Records the request and runs the rest of the chain.
    async fn handle(&self, host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        let request = host.switch_to_http()?.get_request();
        record(format!(
            "mw {NAME} {} {}",
            request.method(),
            request.uri().path()
        ));
        Ok(next.run().await)
    }
}

/// A service that middleware receives through the module.
struct Logger;

#[injectable]
impl Logger {
    /// Creates the service.
    pub fn new() -> Self {
        Self
    }

    /// Writes a line into the journal.
    fn log(&self, line: &str) {
        record(format!("logger {line}"));
    }
}

/// Middleware with a dependency (`LoggerMiddleware` of the NestJS docs).
#[injectable]
struct LoggerMiddleware {
    logger: Arc<Logger>,
}

impl Middleware for LoggerMiddleware {
    /// Logs the path and continues.
    async fn handle(&self, host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        let request = host.switch_to_http()?.get_request();
        self.logger.log(request.uri().path());
        Ok(next.run().await)
    }
}

/// A value that middleware leaves on the request for a guard.
#[derive(Clone)]
struct Seen(&'static str);

/// Middleware that stores [`Seen`] on the request.
#[injectable]
struct TagMiddleware;

impl Middleware for TagMiddleware {
    /// Stores the extension and continues.
    async fn handle(&self, host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        host.set_extension(Seen("by middleware"));
        Ok(next.run().await)
    }
}

/// Guard that records what middleware left on the request.
#[injectable]
struct SeenGuard;

impl CanActivate for SeenGuard {
    /// Records the extension, or `nothing`, and allows the request.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let seen = ctx.extension::<Seen>().map_or("nothing", |seen| seen.0);
        record(format!("guard sees {seen}"));
        Ok(true)
    }
}

/// Middleware that answers without calling `next`.
#[injectable]
struct StopMiddleware;

impl Middleware for StopMiddleware {
    /// Records the call and answers 202.
    async fn handle(&self, _: &ArgumentsHost, _: Next<'_>) -> Result<HttpResponse> {
        record("mw stop");
        let mut response = HttpResponse::new("stopped".into());
        *response.status_mut() = StatusCode::ACCEPTED;
        response
            .headers_mut()
            .insert("x-mw", HeaderValue::from_static("1"));
        Ok(response)
    }
}

/// Middleware that adds a header to whatever the rest of the chain answered.
#[injectable]
struct HeaderMiddleware;

impl Middleware for HeaderMiddleware {
    /// Runs the chain, then adds `x-mw` to the response.
    async fn handle(&self, _: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        let mut response = next.run().await;
        response
            .headers_mut()
            .insert("x-mw", HeaderValue::from_static("after"));
        Ok(response)
    }
}

/// Middleware that fails.
#[injectable]
struct ThrowMiddleware;

impl Middleware for ThrowMiddleware {
    /// Records the call and fails with 403.
    async fn handle(&self, _: &ArgumentsHost, _: Next<'_>) -> Result<HttpResponse> {
        record("mw throw");
        Err(ForbiddenException::new("mw").into())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Controllers
// ---------------------------------------------------------------------------------------------------------------

/// Routes of `cats`. `health` is declared before `:id` and `a/b` is a route of its own.
#[injectable]
struct CatsController;

#[controller("cats")]
impl CatsController {
    /// Answers the path itself.
    #[get]
    fn root(&self) -> &'static str {
        record("handler cats");
        "cats"
    }

    /// Answers GET `cats/health`.
    #[get("health")]
    fn health(&self) -> &'static str {
        record("handler health");
        "health"
    }

    /// Answers POST `cats/health`.
    #[post("health")]
    fn post_health(&self) -> &'static str {
        record("handler post health");
        "post health"
    }

    /// Answers GET `cats/:id`.
    #[get(":id")]
    fn by_id(&self, id: String) -> String {
        record(format!("handler cats/{id}"));
        id
    }

    /// Answers POST `cats/:id`.
    #[post(":id")]
    fn post_by_id(&self, id: String) -> String {
        record(format!("handler post cats/{id}"));
        id
    }

    /// Answers GET `cats/a/b`.
    #[get("a/b")]
    fn deep(&self) -> &'static str {
        record("handler cats/a/b");
        "deep"
    }
}

/// A controller with the one route `pets/:id`, so that a request for `pets/health` is served by a parameter.
#[injectable]
struct PetsController;

#[controller("pets")]
impl PetsController {
    /// Answers GET `pets/:id`.
    #[get(":id")]
    fn by_id(&self, id: String) -> String {
        record(format!("handler pets/{id}"));
        id
    }
}

/// Routes of `dogs`: one per method, and one for every method.
#[injectable]
struct DogsController;

#[controller("dogs")]
impl DogsController {
    /// Answers GET `dogs/x`.
    #[get("x")]
    fn get_x(&self) -> &'static str {
        record("handler GET dogs/x");
        "get"
    }

    /// Answers POST `dogs/x`.
    #[post("x")]
    fn post_x(&self) -> &'static str {
        record("handler POST dogs/x");
        "post"
    }

    /// Answers every method on `dogs/any`.
    #[all("any")]
    fn any(&self) -> &'static str {
        record("handler ALL dogs/any");
        "all"
    }
}

/// A path that starts like `cats` without being below it.
#[injectable]
struct CatsxController;

#[controller("catsx")]
impl CatsxController {
    /// Answers the path itself.
    #[get]
    fn root(&self) -> &'static str {
        record("handler catsx");
        "catsx"
    }
}

/// Sends a request in process. Returns the status and the events it recorded.
async fn run(router: &Router, method: &'static str, path: &str) -> (u16, Vec<String>) {
    let answer = call(method, path).send(router).await;
    (answer.status.as_u16(), take_journal())
}

/// Sends the requests of `cases`, in process, and compares the events that each recorded. A case is the method,
/// the path and the events.
async fn expect_events(router: &Router, cases: &[(&'static str, &str, &[&str])]) {
    for (method, path, expected) in cases {
        let (_, events) = run(router, method, path).await;
        assert_eq!(events, *expected, "{method} {path}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// MW1: what middleware can do
// ---------------------------------------------------------------------------------------------------------------

/// Routes whose pipeline has a guard and an interceptor of its own, behind the middleware.
#[injectable]
struct GuardedController;

#[controller("guarded")]
#[use_guards(Step<'G', 1>)]
#[use_interceptors(Step<'G', 1>)]
impl GuardedController {
    /// Answers.
    #[get]
    fn root(&self) -> &'static str {
        record("handler guarded");
        "guarded"
    }

    /// Fails with 404 in the handler.
    #[get("missing")]
    fn missing(&self) -> Result<&'static str> {
        record("handler missing");
        Err(NotFoundException::new("nothing here").into())
    }

    /// Has a guard that reads what the middleware stored.
    #[get("seen")]
    #[use_guards(SeenGuard)]
    fn seen(&self) -> &'static str {
        record("handler seen");
        "seen"
    }
}

/// Middleware for the routes of [`GuardedController`].
#[module(
    controllers = [GuardedController],
    providers = [Logger, LoggerMiddleware, TagMiddleware, HeaderMiddleware],
    middleware = [
        { apply: [LoggerMiddleware, TagMiddleware, HeaderMiddleware], for_routes: [GuardedController] },
    ],
)]
struct ComposedModule;

/// MW1-a (NestJS: middleware runs before guards, `middleware-module.js`, `registerHandler`): middleware with an
/// injected service runs before the guard and the interceptor of its route, and uses the service.
#[tokio::test]
async fn mw1_a_dependency_and_position() {
    let router = serve::<ComposedModule>().await;
    let (status, events) = run(&router, "GET", "/guarded").await;
    let expected = [
        "logger /guarded",
        "guard G1",
        "before G1",
        "handler guarded",
        "after G1",
    ];
    assert_eq!(
        (status, events),
        (200, expected.map(str::to_owned).to_vec())
    );
}

/// MW1-b (NestJS: `req.user = ..` set by middleware is read by guards): a guard sees what middleware stored on the
/// request.
#[tokio::test]
async fn mw1_b_a_guard_sees_the_extension() {
    let router = serve::<ComposedModule>().await;
    let (_, events) = run(&router, "GET", "/guarded/seen").await;
    assert!(
        events.contains(&"guard sees by middleware".to_owned()),
        "{events:?}"
    );
}

/// MW1-d (NestJS: Express middleware can touch the response): middleware that reads the response of `next` adds its
/// header to an answer that a handler failed with, too.
#[tokio::test]
async fn mw1_d_header_on_success_and_on_a_404() {
    let router = serve::<ComposedModule>().await;
    for (path, status) in [("/guarded", 200), ("/guarded/missing", 404)] {
        let answer = call("GET", path).send(&router).await;
        assert_eq!(answer.status.as_u16(), status, "{path}");
        assert_eq!(answer.header("x-mw"), Some("after"), "{path}");
    }
}

/// Binds middleware that answers by itself.
#[module(
    controllers = [GuardedController],
    providers = [StopMiddleware],
    middleware = [{ apply: [StopMiddleware], for_routes: ["guarded"] }],
)]
struct StoppedModule;

/// MW1-c (NestJS probe `mw2`: a middleware that sends and does not call `next` stops the request): the guard, the
/// interceptor and the handler do not run, and the middleware's response is sent.
#[tokio::test]
async fn mw1_c_middleware_answers_alone() {
    let router = serve::<StoppedModule>().await;
    let answer = call("GET", "/guarded").send(&router).await;
    assert_eq!(answer.plain(), (202, "stopped"));
    assert_eq!(answer.header("x-mw"), Some("1"));
    assert_eq!(take_journal(), ["mw stop"]);
}

// ---------------------------------------------------------------------------------------------------------------
// MW2: order of middleware
// ---------------------------------------------------------------------------------------------------------------

/// Middleware of a module that the root imports.
#[module(providers = [Mw<'D'>], middleware = [{ apply: [Mw<'D'>], for_routes: ["cats"] }])]
struct Depth2Module;

/// Middleware of a module that the root imports, and that the one above imports as well. Its longest path from the
/// root has three modules.
#[module(providers = [Mw<'E'>], middleware = [{ apply: [Mw<'E'>], for_routes: ["cats"] }])]
struct Depth3Module;

/// A module of depth two that imports the one of depth three.
#[module(
    imports = [Depth3Module],
    providers = [Mw<'D'>],
    middleware = [{ apply: [Mw<'D'>], for_routes: ["cats"] }],
)]
struct Depth2ImportsDepth3Module;

/// Root with two bindings of its own, in order, and the middleware of its imports.
#[module(
    imports = [Depth2ImportsDepth3Module, Depth3Module],
    controllers = [CatsController],
    providers = [Mw<'A'>, Mw<'B'>, Mw<'C'>],
    middleware = [
        { apply: [Mw<'A'>, Mw<'B'>], for_routes: ["cats"] },
        { apply: [Mw<'C'>], for_routes: ["cats"] },
    ],
)]
struct OrderModule;

/// MW2-a, MW2-b, MW2-d (NestJS probe `mw2`, `order across modules`): the root's middleware runs first, in the
/// order of its bindings and of `apply`, then the middleware of the module at depth two, then that of depth
/// three, which is the longest path to a module that two modules import.
#[tokio::test]
async fn mw2_order_across_modules() {
    let router = serve::<OrderModule>().await;
    let (_, events) = run(&router, "GET", "/cats/1").await;
    let expected = [
        "mw A GET /cats/1",
        "mw B GET /cats/1",
        "mw C GET /cats/1",
        "mw D GET /cats/1",
        "mw E GET /cats/1",
        "handler cats/1",
    ];
    assert_eq!(events, expected);
}

/// Two bindings of one middleware, both matching `cats/:id`.
#[module(
    controllers = [CatsController],
    providers = [Mw<'A'>],
    middleware = [
        { apply: [Mw<'A'>], for_routes: ["cats"] },
        { apply: [Mw<'A'>], for_routes: [RouteInfo::new(Method::GET, "cats/:id")] },
    ],
)]
struct TwoBindingsModule;

/// One binding whose patterns overlap on `cats/:id`.
#[module(
    controllers = [CatsController],
    providers = [Mw<'A'>],
    middleware = [
        { apply: [Mw<'A'>], for_routes: ["cats", RouteInfo::new(Method::GET, "cats/:id")] },
    ],
)]
struct OneBindingModule;

/// MW2-c, first half (NestJS probe `mw3`, `two bindings both match`): two bindings add the middleware twice.
#[tokio::test]
async fn mw2_c_two_bindings_run_twice() {
    let router = serve::<TwoBindingsModule>().await;
    let (_, events) = run(&router, "GET", "/cats/1").await;
    let expected = ["mw A GET /cats/1", "mw A GET /cats/1", "handler cats/1"];
    assert_eq!(events, expected);
}

/// MW2-c, second half. Rule MW-R2 says that one binding runs a middleware once per route, and the scenario of
/// `0.6-tests.md` expects it from `builder.js` (`removeOverlappedRoutes`). NestJS 12.7.4 does not do that for this
/// pair: probe `mw3`/`mw4` ran `forRoutes('cats', { path: 'cats/:id', method: GET })` twice on `GET /cats/1`, because
/// `removeOverlappedRoutes` only removes a static path that a parameter route of the same method covers (and a
/// static path that an all-methods parameter route covers), never a plain string. Pravel runs it once for every
/// pair of patterns: a difference that the spec does not record (reported).
#[tokio::test]
async fn mw2_c_one_binding_runs_once() {
    let router = serve::<OneBindingModule>().await;
    let (_, events) = run(&router, "GET", "/cats/1").await;
    assert_eq!(events, ["mw A GET /cats/1", "handler cats/1"]);
}

// ---------------------------------------------------------------------------------------------------------------
// MW3: which routes a binding covers
// ---------------------------------------------------------------------------------------------------------------

/// A plain string: everything on and below `cats`.
#[module(
    controllers = [CatsController, PetsController, DogsController, CatsxController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: ["cats"] }],
)]
struct StringModule;

/// MW3-a (NestJS probe `mw1`, `string cats`): a plain string is every method on the path and below it, and a
/// sibling that merely starts with the same letters is not covered. `cats/a/b` is a route here; NestJS also runs
/// the middleware for the paths that no route serves (MW-R6).
#[tokio::test]
async fn mw3_a_a_plain_string_covers_the_path_and_below() {
    let router = serve::<StringModule>().await;
    expect_events(
        &router,
        &[
            ("GET", "/cats", &["mw A GET /cats", "handler cats"]),
            ("GET", "/cats/1", &["mw A GET /cats/1", "handler cats/1"]),
            (
                "GET",
                "/cats/a/b",
                &["mw A GET /cats/a/b", "handler cats/a/b"],
            ),
            (
                "GET",
                "/cats/health",
                &["mw A GET /cats/health", "handler health"],
            ),
            (
                "POST",
                "/cats/health",
                &["mw A POST /cats/health", "handler post health"],
            ),
            (
                "HEAD",
                "/cats/health",
                &["mw A HEAD /cats/health", "handler health"],
            ),
            ("GET", "/catsx", &["handler catsx"]),
            ("GET", "/dogs/x", &["handler GET dogs/x"]),
        ],
    )
    .await;
}

/// One method on one pattern.
#[module(
    controllers = [CatsController, PetsController, DogsController, CatsxController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [RouteInfo::new(Method::GET, "cats/:id")] }],
)]
struct GetByIdModule;

/// MW3-a2 (NestJS probe `mw1`, `GET cats/:id`): `{ path, method }` is that method on that pattern only. GET covers
/// HEAD. `GET /cats/health`, which the route `cats/health` serves, matches the pattern `cats/:id` too, as it does in
/// NestJS, where the pattern is tried against the request path.
#[tokio::test]
async fn mw3_a2_a_method_and_a_pattern() {
    let router = serve::<GetByIdModule>().await;
    expect_events(
        &router,
        &[
            ("GET", "/cats/1", &["mw A GET /cats/1", "handler cats/1"]),
            ("HEAD", "/cats/1", &["mw A HEAD /cats/1", "handler cats/1"]),
            (
                "GET",
                "/cats/health",
                &["mw A GET /cats/health", "handler health"],
            ),
            ("POST", "/cats/health", &["handler post health"]),
            ("POST", "/cats/1", &["handler post cats/1"]),
            ("GET", "/cats", &["handler cats"]),
            ("GET", "/cats/a/b", &["handler cats/a/b"]),
        ],
    )
    .await;
}

/// `exclude` of a method and a path, next to a plain string.
#[module(
    controllers = [CatsController, PetsController, DogsController, CatsxController],
    providers = [Mw<'A'>],
    middleware = [{
        apply: [Mw<'A'>],
        exclude: [RouteInfo::new(Method::GET, "cats/health")],
        for_routes: ["cats"],
    }],
)]
struct ExcludeGetModule;

/// MW3-b (NestJS probe `mw1`, `string cats exclude GET cats/health`): the exclusion covers GET and HEAD on that
/// pattern, and no other method.
#[tokio::test]
async fn mw3_b_exclude_a_method_and_a_path() {
    let router = serve::<ExcludeGetModule>().await;
    expect_events(
        &router,
        &[
            ("GET", "/cats/health", &["handler health"]),
            ("HEAD", "/cats/health", &["handler health"]),
            (
                "POST",
                "/cats/health",
                &["mw A POST /cats/health", "handler post health"],
            ),
            ("GET", "/cats/1", &["mw A GET /cats/1", "handler cats/1"]),
            ("GET", "/cats", &["mw A GET /cats", "handler cats"]),
        ],
    )
    .await;
}

/// `exclude` of the path alone.
#[module(
    controllers = [CatsController, PetsController, DogsController, CatsxController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], exclude: ["cats"], for_routes: ["cats"] }],
)]
struct ExcludeCatsModule;

/// MW3-b2 (NestJS probe `mw1`, `string cats exclude "cats"`): an exclusion matches its own pattern exactly, so
/// `cats` is left out and `cats/1` is not.
#[tokio::test]
async fn mw3_b2_an_exclusion_matches_its_own_pattern() {
    let router = serve::<ExcludeCatsModule>().await;
    expect_events(
        &router,
        &[
            ("GET", "/cats", &["handler cats"]),
            ("GET", "/cats/1", &["mw A GET /cats/1", "handler cats/1"]),
            (
                "GET",
                "/cats/health",
                &["mw A GET /cats/health", "handler health"],
            ),
        ],
    )
    .await;
}

/// MW3-c (NestJS probe `mw1`, `prefix api + string cats`): paths are written without the global prefix.
#[tokio::test]
async fn mw3_c_the_global_prefix() {
    let mut app = launch::<StringModule>().await;
    app.set_global_prefix("api");
    let router = start(&mut app).await;
    expect_events(
        &router,
        &[
            (
                "GET",
                "/api/cats/health",
                &["mw A GET /api/cats/health", "handler health"],
            ),
            ("GET", "/cats/health", &[]),
        ],
    )
    .await;
}

/// A binding for a path that no route has.
#[module(
    controllers = [CatsController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: ["nothing", "cats"] }],
)]
struct NothingModule;

/// MW3-d: a pattern that matches no route logs one warning at `init`, and nothing else does.
#[tokio::test]
async fn mw3_d_a_pattern_without_a_route_warns() {
    let log = Log::new();
    let _recorder = Recorder::install(&log);
    let mut app = launch::<NothingModule>().await;
    let _ = start(&mut app).await;
    let warnings: Vec<_> = log
        .events()
        .into_iter()
        .filter(|line| line.starts_with("WARN"))
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("nothing"), "{warnings:?}");
}

/// A method-bound wildcard.
#[module(
    controllers = [CatsController, PetsController, DogsController, CatsxController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [RouteInfo::new(Method::GET, "dogs/*rest")] }],
)]
struct WildcardGetModule;

/// MW3-f (NestJS probe `mw3`, `GET dogs/*path`): a wildcard with a method covers that method only. GET covers
/// HEAD; a POST route and an all-methods route answered by POST are left alone.
#[tokio::test]
async fn mw3_f_a_wildcard_with_a_method() {
    let router = serve::<WildcardGetModule>().await;
    expect_events(
        &router,
        &[
            (
                "GET",
                "/dogs/x",
                &["mw A GET /dogs/x", "handler GET dogs/x"],
            ),
            (
                "HEAD",
                "/dogs/x",
                &["mw A HEAD /dogs/x", "handler GET dogs/x"],
            ),
            ("POST", "/dogs/x", &["handler POST dogs/x"]),
            (
                "GET",
                "/dogs/any",
                &["mw A GET /dogs/any", "handler ALL dogs/any"],
            ),
            ("POST", "/dogs/any", &["handler ALL dogs/any"]),
        ],
    )
    .await;
}

/// A binding for one method on a route that answers every method.
#[module(
    controllers = [CatsController, PetsController, DogsController, CatsxController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [RouteInfo::new(Method::POST, "dogs/any")] }],
)]
struct PostOnAllModule;

/// MW3-g (NestJS probe `mw3`, `POST dogs/any (all route)`): a method-bound pattern on an `#[all]` route covers that
/// method of the route and no other.
#[tokio::test]
async fn mw3_g_a_method_on_an_all_route() {
    let router = serve::<PostOnAllModule>().await;
    expect_events(
        &router,
        &[
            (
                "POST",
                "/dogs/any",
                &["mw A POST /dogs/any", "handler ALL dogs/any"],
            ),
            ("GET", "/dogs/any", &["handler ALL dogs/any"]),
            ("PATCH", "/dogs/any", &["handler ALL dogs/any"]),
        ],
    )
    .await;
}

// ---------------------------------------------------------------------------------------------------------------
// MW4 to MW7
// ---------------------------------------------------------------------------------------------------------------

/// Routes that have a filter of their own, behind failing middleware.
#[injectable]
struct FilteredController;

#[controller("filtered")]
#[use_filters(Step<'C', 1>)]
impl FilteredController {
    /// Would answer.
    #[get]
    fn root(&self) -> &'static str {
        record("handler filtered");
        "filtered"
    }
}

/// Failing middleware in front of a controller with a filter.
#[module(
    controllers = [FilteredController],
    providers = [ThrowMiddleware],
    middleware = [{ apply: [ThrowMiddleware], for_routes: [FilteredController] }],
)]
struct ThrowingModule;

/// MW4-a (NestJS probe `mw2`, `middleware throws, global filter = true`): an error of middleware goes to the global
/// filters; the filter of the controller does not see it.
#[tokio::test]
async fn mw4_a_the_global_filter_answers() {
    let mut app = launch::<ThrowingModule>().await;
    app.use_global_filters(Step::<'G', 1>);
    let router = start(&mut app).await;
    let answer = call("GET", "/filtered").send(&router).await;
    assert_eq!(answer.plain(), (403, "filter G1"));
    assert_eq!(take_journal(), ["mw throw", "filter G1"]);
}

/// MW4-b (NestJS probe `mw2`, `global filter = false`): without a global filter the default answer is the
/// exception's own, and the controller's filter stays out of it.
#[tokio::test]
async fn mw4_b_the_default_answer() {
    let router = serve::<ThrowingModule>().await;
    let answer = call("GET", "/filtered").send(&router).await;
    let body = json!({ "message": "mw", "error": "Forbidden", "statusCode": 403 });
    assert_eq!(answer.json(), (403, body));
    assert_eq!(take_journal(), ["mw throw"]);
}

/// A binding that covers everything.
#[module(
    controllers = [CatsController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: ["*rest"] }],
)]
struct EverythingModule;

/// MW5 (recorded deviation MW-R6; NestJS probe `mw3`, `*rest binding on unmatched`, runs the middleware for
/// `GET /nowhere`): a request that no route serves does not reach the middleware, and still gets the 404.
#[tokio::test]
async fn mw5_unmatched_requests_skip_middleware() {
    let router = serve::<EverythingModule>().await;
    let answer = call("GET", "/nowhere").send(&router).await;
    assert_eq!(answer.status, 404);
    assert_eq!(take_journal(), [] as [&str; 0]);
    let (_, events) = run(&router, "GET", "/cats/1").await;
    assert_eq!(events, ["mw A GET /cats/1", "handler cats/1"]);
}

/// A controller written without macros: `cats/:id` and `cats/health`.
fn by_hand() -> ControllerBuilder<TestController> {
    let by_id = RouteBuilder::get(":id").handler(|_: Arc<TestController>| async {
        record("handler cats/id");
        Ok::<_, Exception>("id")
    });
    let health = RouteBuilder::get("health").handler(|_: Arc<TestController>| async {
        record("handler health");
        Ok::<_, Exception>("health")
    });
    ControllerBuilder::new("cats").route(by_id).route(health)
}

/// MW7 is the macro form, which every test above uses. Its twin without macros: the same bindings through
/// `ModuleBuilder::apply`, here for MW2-a/MW2-b (`apply` order) and MW3-b (an exclusion of GET covers HEAD).
#[tokio::test]
async fn mw7_builder_form() {
    let mut routes = Some(by_hand());
    let setup = Setup::new(move |_, module| {
        let Some(routes) = routes.take() else {
            return;
        };
        module.controller(&Arc::new(TestController), routes);
        module
            .apply(Mw::<'A'>)
            .apply(Mw::<'B'>)
            .exclude(RouteInfo::new(Method::GET, "cats/health"))
            .for_routes(["cats"]);
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    let router = start(&mut app).await;
    start_journal();
    expect_events(
        &router,
        &[
            (
                "GET",
                "/cats/1",
                &["mw A GET /cats/1", "mw B GET /cats/1", "handler cats/id"],
            ),
            ("HEAD", "/cats/health", &["handler health"]),
        ],
    )
    .await;
}

// ---------------------------------------------------------------------------------------------------------------
// Seams: a path binding against the route that serves the request
// ---------------------------------------------------------------------------------------------------------------

/// A binding for a literal path that the parameter route `pets/:id` serves.
#[module(
    controllers = [PetsController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [RouteInfo::new(Method::GET, "pets/health")] }],
)]
struct LiteralOnParameterModule;

/// A binding for `pets`, with an exclusion of a literal path that the parameter route serves.
#[module(
    controllers = [PetsController],
    providers = [Mw<'A'>],
    middleware = [{
        apply: [Mw<'A'>],
        exclude: [RouteInfo::new(Method::GET, "pets/health")],
        for_routes: ["pets"],
    }],
)]
struct ExcludeLiteralOnParameterModule;

/// A binding for `cats`, with an exclusion that is a parameter, and a route that is a literal.
#[module(
    controllers = [CatsController],
    providers = [Mw<'A'>],
    middleware = [{
        apply: [Mw<'A'>],
        exclude: [RouteInfo::new(Method::GET, "cats/:id")],
        for_routes: ["cats"],
    }],
)]
struct ExcludeParameterOnLiteralModule;

/// MW3-h, the seam of a pattern against another pattern (NestJS probe `mw1`, `string cats exclude GET cats/:id`, and
/// `mw3`): a binding or an exclusion that has a parameter covers the request for a literal path that another route
/// serves, because the parameter matches the segment. This direction works.
#[tokio::test]
async fn mw3_h_a_parameter_covers_a_literal_route() {
    let router = serve::<ExcludeParameterOnLiteralModule>().await;
    expect_events(
        &router,
        &[
            ("GET", "/cats/health", &["handler health"]),
            ("GET", "/cats/1", &["handler cats/1"]),
            ("GET", "/cats", &["mw A GET /cats", "handler cats"]),
            (
                "POST",
                "/cats/health",
                &["mw A POST /cats/health", "handler post health"],
            ),
        ],
    )
    .await;
}

/// MW3-i (NestJS probe `mw1`, `GET cats/health, but route is :id only`): a binding for `GET pets/health` runs for
/// the request `GET /pets/health`, which only the route `pets/:id` serves, and for its HEAD; `GET /pets/1` is not
/// covered.
#[tokio::test]
async fn mw3_i_a_literal_binding_runs_for_a_parameter_route() {
    let router = serve::<LiteralOnParameterModule>().await;
    expect_events(
        &router,
        &[
            (
                "GET",
                "/pets/health",
                &["mw A GET /pets/health", "handler pets/health"],
            ),
            (
                "HEAD",
                "/pets/health",
                &["mw A HEAD /pets/health", "handler pets/health"],
            ),
            ("GET", "/pets/1", &["handler pets/1"]),
        ],
    )
    .await;
}

/// MW3-j (NestJS probe `mw1`, `string pets exclude GET pets/health (route :id only)`): an exclusion of
/// `GET pets/health` leaves out the request for that path, and its HEAD, although the route that serves it is
/// `pets/:id`; the other ids are covered.
#[tokio::test]
async fn mw3_j_a_literal_exclusion_covers_a_parameter_route() {
    let router = serve::<ExcludeLiteralOnParameterModule>().await;
    expect_events(
        &router,
        &[
            ("GET", "/pets/health", &["handler pets/health"]),
            ("HEAD", "/pets/health", &["handler pets/health"]),
            ("GET", "/pets/1", &["mw A GET /pets/1", "handler pets/1"]),
        ],
    )
    .await;
}

/// MW3-k, the same seam with a global prefix, URI versioning with a default version, and an exclusion (NestJS probe
/// `mw5`): the binding for `GET pets/health` runs on `/api/v1/pets/health`, served by `pets/:id`.
#[tokio::test]
async fn mw3_k_prefix_and_version_do_not_change_the_match() {
    let mut app = launch::<LiteralOnParameterModule>().await;
    app.set_global_prefix("api");
    app.enable_versioning(VersioningOptions::uri().default_version("1"));
    let router = start(&mut app).await;
    expect_events(
        &router,
        &[
            (
                "GET",
                "/api/v1/pets/health",
                &["mw A GET /api/v1/pets/health", "handler pets/health"],
            ),
            ("GET", "/api/v1/pets/1", &["handler pets/1"]),
        ],
    )
    .await;
    let mut app = launch::<ExcludeLiteralOnParameterModule>().await;
    app.set_global_prefix("api");
    app.enable_versioning(VersioningOptions::uri().default_version("1"));
    let router = start(&mut app).await;
    expect_events(
        &router,
        &[
            ("GET", "/api/v1/pets/health", &["handler pets/health"]),
            (
                "GET",
                "/api/v1/pets/1",
                &["mw A GET /api/v1/pets/1", "handler pets/1"],
            ),
        ],
    )
    .await;
}

/// MW3-l, a binding of `pets` and the prefix excluded for the route that serves it (NestJS probe `mw5`, last case):
/// `set_global_prefix_excluding("api", [GET pets/:id])` serves `/pets/1` without the prefix, and the binding for
/// `pets` follows the route there.
#[tokio::test]
async fn mw3_l_a_route_left_out_of_the_prefix_keeps_its_middleware() {
    #[module(
        controllers = [PetsController],
        providers = [Mw<'A'>],
        middleware = [{ apply: [Mw<'A'>], for_routes: ["pets"] }],
    )]
    struct PetsModule;

    let mut app = launch::<PetsModule>().await;
    app.set_global_prefix_excluding("api", [RouteInfo::new(Method::GET, "pets/:id")]);
    let router = start(&mut app).await;
    expect_events(
        &router,
        &[
            ("GET", "/pets/1", &["mw A GET /pets/1", "handler pets/1"]),
            ("GET", "/api/pets/1", &[]),
        ],
    )
    .await;
}

// ---------------------------------------------------------------------------------------------------------------
// Seam: everything on one versioned route
// ---------------------------------------------------------------------------------------------------------------

/// A version-2 controller with an enhancer of every kind at both levels, behind two middleware.
#[injectable]
struct SeamController;

#[controller("cats", version = "2")]
#[use_guards(Step<'C', 1>)]
#[use_interceptors(Step<'C', 1>)]
#[use_pipes(Step<'C', 1>)]
#[use_filters(Step<'C', 1>)]
impl SeamController {
    /// Succeeds, reading the path parameter through a pipe of its own.
    #[get("ok/:id")]
    #[use_guards(Step<'M', 1>)]
    #[use_interceptors(Step<'M', 1>)]
    #[use_pipes(Step<'M', 1>)]
    fn ok(&self, #[param("id", Step<'P', 1>)] id: Value) -> Value {
        record("handler ok");
        id
    }

    /// Fails with 404 in the handler, with a filter at the controller level and one at the global level.
    #[get("fail")]
    fn fail(&self) -> Result<()> {
        record("handler fail");
        Err(NotFoundException::new("nothing").into())
    }

    /// Has a guard of its own with a decorator below it.
    #[get("deco")]
    #[use_guards(Step<'M', 1>)]
    #[apply(second_decorator())]
    fn deco(&self) {
        record("handler deco");
    }
}

/// The controller, with its two middleware in one binding.
#[module(
    controllers = [SeamController],
    providers = [Mw<'A'>, Mw<'B'>],
    middleware = [{ apply: [Mw<'A'>, Mw<'B'>], for_routes: [SeamController] }],
)]
struct SeamModule;

/// Serves [`SeamModule`] with URI versioning and one global enhancer of every kind.
async fn seam() -> Router {
    let mut app = launch::<SeamModule>().await;
    app.enable_versioning(VersioningOptions::uri())
        .use_global_guards(Step::<'G', 1>)
        .use_global_interceptors(Step::<'G', 1>)
        .use_global_pipes(Step::<'G', 1>)
        .use_global_filters(Step::<'G', 1>);
    start(&mut app).await
}

/// P1, P4, P6 and MW-R2 together on one versioned route (NestJS probe `mw2`, `full seam`): the middleware in the
/// order of `apply`, the guards global, controller, method, the interceptors in the same order, the pipes global,
/// controller, method, then the parameter's own, the handler, and the interceptors in reverse.
#[tokio::test]
async fn seam_a_the_whole_order_on_a_versioned_route() {
    let router = seam().await;
    let (status, events) = run(&router, "GET", "/v2/cats/ok/7").await;
    let expected = [
        "mw A GET /v2/cats/ok/7",
        "mw B GET /v2/cats/ok/7",
        "guard G1",
        "guard C1",
        "guard M1",
        "before G1",
        "before C1",
        "before M1",
        "pipe G1 Param(id)",
        "pipe C1 Param(id)",
        "pipe M1 Param(id)",
        "pipe P1 Param(id)",
        "handler ok",
        "after M1",
        "after C1",
        "after G1",
    ];
    assert_eq!(
        (status, events),
        (200, expected.map(str::to_owned).to_vec())
    );
}

/// P7 on the same route (NestJS probe `mw2`, `full seam`, `/v2/cats/fail`): the error of the handler goes back
/// through the interceptors, then the nearest filter, the controller's, answers, and the global one does not run.
#[tokio::test]
async fn seam_b_a_failure_on_a_versioned_route() {
    let router = seam().await;
    let answer = call("GET", "/v2/cats/fail").send(&router).await;
    assert_eq!(answer.plain(), (404, "filter C1"));
    let expected = [
        "mw A GET /v2/cats/fail",
        "mw B GET /v2/cats/fail",
        "guard G1",
        "guard C1",
        "before G1",
        "before C1",
        "handler fail",
        "after C1",
        "after G1",
        "filter C1",
    ];
    assert_eq!(take_journal(), expected);
}

/// P7 and MW-R6 (NestJS probe `mw2`, `/v1/cats/ok/7`): the wrong version has no route, so the middleware, the
/// guards and the controller's filter stay out, and the global filter answers the 404.
#[tokio::test]
async fn seam_c_the_wrong_version() {
    let router = seam().await;
    let answer = call("GET", "/v1/cats/ok/7").send(&router).await;
    assert_eq!(answer.plain(), (404, "filter G1"));
    assert_eq!(take_journal(), ["filter G1"]);
}

/// CD2-a on the versioned route of the seam: the guard that a decorator below `#[use_guards]` adds runs after the
/// guards of the levels above it and before the method's own, and the middleware still runs first.
#[tokio::test]
async fn seam_e_a_decorator_on_a_versioned_route() {
    let router = seam().await;
    let (status, events) = run(&router, "GET", "/v2/cats/deco").await;
    let expected = [
        "mw A GET /v2/cats/deco",
        "mw B GET /v2/cats/deco",
        "guard G1",
        "guard C1",
        "guard D1",
        "guard M1",
        "before G1",
        "before C1",
        "handler deco",
        "after C1",
        "after G1",
    ];
    assert_eq!(
        (status, events),
        (200, expected.map(str::to_owned).to_vec())
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Seam: #[apply] mixed with #[use_guards]
// ---------------------------------------------------------------------------------------------------------------

/// Metadata of the decorators.
static K: MetadataKey<&'static str> = MetadataKey::new("k");

/// A decorator with a guard and a value.
fn first_decorator() -> Decorators {
    Decorators::new()
        .use_guards(Step::<'B', 1>)
        .set_metadata(&K, "d1")
}

/// A decorator with a value and a guard.
fn second_decorator() -> Decorators {
    Decorators::new()
        .set_metadata(&K, "d2")
        .use_guards(Step::<'D', 1>)
}

/// Guard that records the metadata it can read.
#[injectable]
struct ReaderGuard;

impl CanActivate for ReaderGuard {
    /// Records the value of `K` on the handler and on the class, and allows the request.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let handler = ctx.get_handler().metadata().get(&K);
        let class = ctx.get_class().metadata().get(&K);
        record(format!("K={handler:?} class={class:?}"));
        Ok(true)
    }
}

/// Routes with decorators above and below `#[use_guards]`, on a class that has them too.
#[injectable]
struct DecorController;

#[controller("decor")]
#[apply(second_decorator())]
#[use_guards(Step<'E', 1>)]
impl DecorController {
    /// Guard above, decorator below.
    #[get("a")]
    #[use_guards(Step<'A', 1>)]
    #[apply(first_decorator())]
    fn a(&self) {}

    /// Decorator above, guard below.
    #[get("b")]
    #[apply(first_decorator())]
    #[use_guards(Step<'A', 1>)]
    fn b(&self) {}

    /// Two decorators with a value each, and a reader.
    #[get("c")]
    #[apply(first_decorator())]
    #[apply(second_decorator())]
    #[use_guards(ReaderGuard)]
    fn c(&self) {}

    /// An attribute above a decorator, and a reader.
    #[get("e")]
    #[set_metadata(K, "attribute")]
    #[apply(second_decorator())]
    #[use_guards(ReaderGuard)]
    fn e(&self) {}
}

/// The controller above.
#[module(controllers = [DecorController])]
struct DecorModule;

/// CD2-a, CD2-b, CD2-c, mixed with `#[use_guards]` (NestJS probe `dec`, which applies `applyDecorators` and
/// `UseGuards` bottom-up): an attribute applies after the ones below it, so the guards of a decorator below
/// `#[use_guards]` come first, and above it come last. The class's own decorator comes after the class's guard.
/// The value set last, by the top attribute, wins, and a class keeps its own.
#[tokio::test]
async fn seam_d_apply_and_use_guards() {
    let router = serve::<DecorModule>().await;
    let class = ["guard E1", "guard D1"];
    let expected = [
        ("/decor/a", vec!["guard B1", "guard A1"]),
        ("/decor/b", vec!["guard A1", "guard B1"]),
        (
            "/decor/c",
            vec!["K=Some(\"d1\") class=Some(\"d2\")", "guard D1", "guard B1"],
        ),
        (
            "/decor/e",
            vec!["K=Some(\"attribute\") class=Some(\"d2\")", "guard D1"],
        ),
    ];
    for (path, own) in expected {
        let (status, events) = run(&router, "GET", path).await;
        let all: Vec<_> = class
            .iter()
            .chain(own.iter())
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!((status, events), (200, all), "{path}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Seam: HEAD
// ---------------------------------------------------------------------------------------------------------------

/// Routes that a HEAD request meets: a GET route with a guard and an interceptor, an all-methods route, explicit
/// HEAD routes declared before and after their GET twin, and a POST route.
#[injectable]
struct HeadController;

#[controller("heads")]
impl HeadController {
    /// Answers GET, with a guard and an interceptor, behind a middleware.
    #[get("x")]
    #[use_guards(Step<'M', 1>)]
    #[use_interceptors(Step<'M', 1>)]
    fn get_x(&self) -> &'static str {
        record("handler get");
        "get"
    }

    /// Answers every method, behind a guard.
    #[all("any")]
    #[use_guards(Step<'M', 1>)]
    fn any(&self) -> &'static str {
        record("handler all");
        "all"
    }

    /// Answers GET, declared before its HEAD.
    #[get("y")]
    fn get_y(&self) -> &'static str {
        record("handler get y");
        "y"
    }

    /// Answers HEAD of `y`.
    #[head("y")]
    #[http_code(StatusCode::NO_CONTENT)]
    fn head_y(&self) {
        record("handler head y");
    }

    /// Answers HEAD of `w`, declared before its GET.
    #[head("w")]
    #[http_code(StatusCode::NO_CONTENT)]
    fn head_w(&self) {
        record("handler head w");
    }

    /// Answers GET of `w`.
    #[get("w")]
    fn get_w(&self) -> &'static str {
        record("handler get w");
        "w"
    }

    /// Answers POST only.
    #[post("p")]
    fn post_p(&self) -> &'static str {
        record("handler post");
        "post"
    }
}

/// The routes above, with a middleware for `GET heads/x`.
#[module(
    controllers = [HeadController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [RouteInfo::new(Method::GET, "heads/x")] }],
)]
struct HeadModule;

/// HEAD on a GET route runs everything a GET runs (NestJS probe `head`, `HEAD /cats/x`: middleware, guard,
/// interceptor and handler run; the answer is 200 without a body).
#[tokio::test]
async fn head_a_on_a_get_route_runs_the_pipeline() {
    let router = serve::<HeadModule>().await;
    let answer = call("HEAD", "/heads/x").send(&router).await;
    assert_eq!((answer.status.as_u16(), answer.body.len()), (200, 0));
    let expected = [
        "mw A HEAD /heads/x",
        "guard M1",
        "before M1",
        "handler get",
        "after M1",
    ];
    assert_eq!(take_journal(), expected);
}

/// HEAD on an all-methods route runs the handler (NestJS probe `head`, `HEAD /cats/any`).
#[tokio::test]
async fn head_b_on_an_all_route() {
    let router = serve::<HeadModule>().await;
    let answer = call("HEAD", "/heads/any").send(&router).await;
    assert_eq!((answer.status.as_u16(), answer.body.len()), (200, 0));
    assert_eq!(take_journal(), ["guard M1", "handler all"]);
}

/// SM-R3 (NestJS probe `head`, `HEAD /cats/y`): an explicit HEAD route wins over the HEAD answer of the GET route,
/// whichever of the two is declared first.
#[tokio::test]
async fn head_c_an_explicit_head_wins() {
    let router = serve::<HeadModule>().await;
    for (path, handler) in [
        ("/heads/y", "handler head y"),
        ("/heads/w", "handler head w"),
    ] {
        let answer = call("HEAD", path).send(&router).await;
        assert_eq!(
            (answer.status.as_u16(), answer.body.len()),
            (204, 0),
            "{path}"
        );
        assert_eq!(take_journal(), [handler], "{path}");
    }
    let answer = call("GET", "/heads/y").send(&router).await;
    assert_eq!(answer.plain(), (200, "y"));
}

/// HEAD on a route that only has POST, or on no route, is a 404 without a body, and nothing runs (NestJS probe
/// `head`, `HEAD /cats/p`, `HEAD /cats/nowhere`).
#[tokio::test]
async fn head_d_without_a_get_route() {
    let router = serve::<HeadModule>().await;
    for path in ["/heads/p", "/heads/nowhere"] {
        let answer = call("HEAD", path).send(&router).await;
        assert_eq!(
            (answer.status.as_u16(), answer.body.len()),
            (404, 0),
            "{path}"
        );
        assert_eq!(take_journal(), [] as [&str; 0], "{path}");
    }
}

/// An application listening on a free port, in a task of the test.
struct Live {
    address: SocketAddr,
    handle: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

impl Live {
    /// Starts serving `app` on port 0 of the loopback address.
    async fn start<M: Module>(mut app: App<M, AxumAdapter>) -> Self {
        app.init().await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        Self {
            address: listener.local_addr().unwrap(),
            handle: app.shutdown_handle(),
            task: tokio::spawn(app.listen(listener)),
        }
    }

    /// Stops the application and waits until `listen` returns.
    async fn stop(self) {
        self.handle.shutdown();
        within("listen returns", self.task).await.unwrap().unwrap();
    }
}

/// HEAD over a socket (NestJS probe `head`, headers of `HEAD /cats/x`): the answer has the headers of the GET
/// answer, `Content-Length` included, and no body.
#[tokio::test]
async fn head_e_headers_on_the_wire() {
    let live = Live::start(launch::<HeadModule>().await).await;
    let get = within("get", exchange(live.address, "GET", "/heads/x", &[])).await;
    let head = within("head", exchange(live.address, "HEAD", "/heads/x", &[])).await;
    assert_eq!((get.status, get.text()), (200, "get"));
    assert_eq!((head.status, head.body.len()), (200, 0));
    assert_eq!(head.header("content-length"), get.header("content-length"));
    assert_eq!(head.header("content-type"), get.header("content-type"));
    live.stop().await;
}

/// A controller with several versions and a guard.
#[injectable]
struct VersionedHeadController;

#[controller("vh", version = ["1", "2"])]
impl VersionedHeadController {
    /// Answers GET for versions 1 and 2, behind a guard.
    #[get("x")]
    #[use_guards(Step<'M', 1>)]
    fn x(&self) -> &'static str {
        record("handler x");
        "x"
    }

    /// Answers every request.
    #[get("n")]
    #[version(VERSION_NEUTRAL)]
    fn neutral(&self) -> &'static str {
        record("handler neutral");
        "neutral"
    }
}

/// The controller above.
#[module(controllers = [VersionedHeadController])]
struct VersionedHeadModule;

/// HEAD under URI versioning (NestJS probe `head`, `uri versioned`): the path of the version runs the GET route's
/// pipeline, an unknown version is a 404, and a neutral route answers without a segment.
#[tokio::test]
async fn head_f_under_uri_versioning() {
    let mut app = launch::<VersionedHeadModule>().await;
    app.enable_versioning(VersioningOptions::uri());
    let router = start(&mut app).await;
    for (path, status, events) in [
        ("/v1/vh/x", 200, vec!["guard M1", "handler x"]),
        ("/v2/vh/x", 200, vec!["guard M1", "handler x"]),
        ("/v3/vh/x", 404, vec![]),
        ("/vh/n", 200, vec!["handler neutral"]),
    ] {
        let answer = call("HEAD", path).send(&router).await;
        assert_eq!(
            (answer.status.as_u16(), answer.body.len()),
            (status, 0),
            "{path}"
        );
        assert_eq!(take_journal(), events, "{path}");
    }
}

/// HEAD under header versioning (NestJS probe `head`, `header versioned`): the version in the header picks the
/// route as for GET, a version nobody has and a missing one are 404, and the neutral route answers.
#[tokio::test]
async fn head_g_under_header_versioning() {
    let mut app = launch::<VersionedHeadModule>().await;
    app.enable_versioning(VersioningOptions::header("x-api-version"));
    let router = start(&mut app).await;
    for (path, version, status, events) in [
        ("/vh/x", Some("1"), 200, vec!["guard M1", "handler x"]),
        ("/vh/x", Some("3"), 404, vec![]),
        ("/vh/x", None, 404, vec![]),
        ("/vh/n", None, 200, vec!["handler neutral"]),
    ] {
        let mut request = call("HEAD", path);
        if let Some(version) = version {
            request = request.header("x-api-version", version);
        }
        let answer = request.send(&router).await;
        let wanted = (status, 0);
        assert_eq!(
            (answer.status.as_u16(), answer.body.len()),
            wanted,
            "{path} {version:?}"
        );
        assert_eq!(take_journal(), events, "{path} {version:?}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// VR: versioning
// ---------------------------------------------------------------------------------------------------------------

/// Defines a controller on the path `cats` with the version given and one GET route that records `handler <name>`.
macro_rules! versioned {
    ($class:ident, $name:literal, $($version:tt)*) => {
        #[injectable]
        struct $class;

        #[controller("cats" $($version)*)]
        impl $class {
            /// Answers with its name.
            #[get]
            fn list(&self) -> &'static str {
                record(concat!("handler ", $name));
                $name
            }
        }
    };
}

versioned!(V1Cats, "v1", , version = "1");
versioned!(V2Cats, "v2", , version = "2");
versioned!(NeutralCats, "neutral", , version = VERSION_NEUTRAL);
versioned!(ListCats, "list", , version = ["1", VERSION_NEUTRAL]);
versioned!(PlainCats, "unversioned",);

/// Defines a module that lists the controllers given.
macro_rules! module_of {
    ($name:ident, [$($controller:ident),+]) => {
        #[module(controllers = [$($controller),+])]
        struct $name;
    };
}

module_of!(V1V2, [V1Cats, V2Cats]);
module_of!(V1Neutral, [V1Cats, NeutralCats]);
module_of!(NeutralV1, [NeutralCats, V1Cats]);
module_of!(ListOnly, [ListCats]);
module_of!(PlainV2, [PlainCats, V2Cats]);
module_of!(V2Plain, [V2Cats, PlainCats]);
module_of!(V1Only, [V1Cats]);

/// Serves `M` with `options`.
async fn versioned_app<M: Module>(options: VersioningOptions) -> Router {
    let mut app = launch::<M>().await;
    app.enable_versioning(options);
    start(&mut app).await
}

/// Sends GET to `/cats` with an optional header and returns the status and the body.
async fn get_cats(router: &Router, header: Option<(&'static str, &str)>) -> (u16, String) {
    let mut request = call("GET", "/cats");
    if let Some((name, value)) = header {
        request = request.header(name, value);
    }
    let answer = request.send(router).await;
    (answer.status.as_u16(), answer.text().to_owned())
}

/// VR1 (NestJS: `enableVersioning` is what turns versions on; without it `@Version` is not read): versions are
/// ignored and the path is unchanged.
#[tokio::test]
async fn vr1_without_versioning_enabled() {
    let router = serve::<V1Only>().await;
    assert_eq!(get_cats(&router, None).await, (200, "v1".to_owned()));
    let answer = call("GET", "/v1/cats").send(&router).await;
    assert_eq!(answer.status, 404);
}

/// VR3-a (NestJS probe `ver`, `VR3-a`): handlers of versions 1 and 2 on one path; the header picks one, a version
/// nobody has is a 404 `Cannot GET /cats`, and so is a missing header.
#[tokio::test]
async fn vr3_a_header_versioning() {
    let router = versioned_app::<V1V2>(VersioningOptions::header("X-API-Version")).await;
    let ask = |value| get_cats(&router, value);
    assert_eq!(ask(Some(("x-api-version", "1"))).await, (200, "v1".into()));
    assert_eq!(ask(Some(("x-api-version", "2"))).await, (200, "v2".into()));
    let body = json!({ "message": "Cannot GET /cats", "error": "Not Found", "statusCode": 404 });
    for value in [Some(("x-api-version", "3")), None] {
        let answer = call("GET", "/cats");
        let answer = match value {
            Some((name, value)) => answer.header(name, value),
            None => answer,
        };
        assert_eq!(answer.send(&router).await.json(), (404, body.clone()));
    }
}

/// VR3-b and VR-R5 (NestJS probe `ver`, `VR3-b`): a handler of version 1 and a neutral one on one path. Version 1
/// goes to the first, no header to the neutral one, and an unknown version to the neutral one too. NestJS picks the
/// first handler registered that fits, so with the neutral one registered first it answers version 1 too (probe
/// `VR3-b neutral registered first`); pravel prefers the exact match whatever the order. Recorded as VR-R5.
#[tokio::test]
async fn vr3_b_neutral_and_exact_handlers() {
    for router in [
        versioned_app::<V1Neutral>(VersioningOptions::header("X-API-Version")).await,
        versioned_app::<NeutralV1>(VersioningOptions::header("X-API-Version")).await,
    ] {
        let version = |value| get_cats(&router, Some(("x-api-version", value)));
        assert_eq!(version("1").await, (200, "v1".into()));
        assert_eq!(version("9").await, (200, "neutral".into()));
        assert_eq!(get_cats(&router, None).await, (200, "neutral".into()));
    }
}

/// VR3-c (NestJS probe `ver`, `VR3-c`): a list with `VERSION_NEUTRAL` answers a request without a version and
/// version 1, and not version 2.
#[tokio::test]
async fn vr3_c_a_list_with_neutral() {
    let router = versioned_app::<ListOnly>(VersioningOptions::header("X-API-Version")).await;
    assert_eq!(get_cats(&router, None).await, (200, "list".into()));
    assert_eq!(
        get_cats(&router, Some(("x-api-version", "1"))).await,
        (200, "list".into())
    );
    assert_eq!(get_cats(&router, Some(("x-api-version", "2"))).await.0, 404);
}

/// VR3-d (NestJS probe `ver`, `MEDIA_TYPE`): the version is the key in `Accept`, and spaces around it do not matter;
/// an `Accept` without it is a 404.
#[tokio::test]
async fn vr3_d_media_type_versioning() {
    let router = versioned_app::<V1V2>(VersioningOptions::media_type("v")).await;
    for (accept, expected) in [
        ("application/json;v=2", (200, "v2")),
        ("application/json;v=1", (200, "v1")),
        ("application/json; v=2", (200, "v2")),
        ("application/json", (404, "")),
    ] {
        let (status, body) = get_cats(&router, Some(("accept", accept))).await;
        assert_eq!(
            (status, body.starts_with(expected.1)),
            (expected.0, true),
            "{accept}"
        );
    }
}

/// VR3-e: a Tower layer added with `map_router` writes the header from a query parameter (the replacement for
/// CUSTOM versioning, VR-R8), and header versioning reads it.
#[tokio::test]
async fn vr3_e_a_layer_computes_the_version() {
    let mut app = launch::<V1V2>().await;
    app.enable_versioning(VersioningOptions::header("X-API-Version"));
    app.get_http_adapter_mut().unwrap().map_router(|router| {
        router.layer(axum::middleware::from_fn(
            |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                let version = request
                    .uri()
                    .query()
                    .and_then(|query| query.strip_prefix("api="));
                if let Some(version) = version.and_then(|version| version.parse().ok()) {
                    request.headers_mut().insert("x-api-version", version);
                }
                next.run(request).await
            },
        ))
    });
    let router = start(&mut app).await;
    for (query, expected) in [("?api=2", "v2"), ("?api=1", "v1")] {
        let answer = call("GET", format!("/cats{query}")).send(&router).await;
        assert_eq!(answer.plain(), (200, expected), "{query}");
    }
}

/// VR3-g and VR-R5 (NestJS probe `ver`, `VR3-g`): an unversioned controller next to a controller of version 2. The
/// header 2 goes to the controller of version 2, no header or another version to the unversioned one. NestJS
/// answers the unversioned one for header 2 when it is registered first (probe `VR3-g unversioned first`);
/// pravel prefers the exact match whatever the order (VR-R5).
#[tokio::test]
async fn vr3_g_an_unversioned_controller_next_to_a_versioned_one() {
    for router in [
        versioned_app::<PlainV2>(VersioningOptions::header("X-API-Version")).await,
        versioned_app::<V2Plain>(VersioningOptions::header("X-API-Version")).await,
    ] {
        let version = |value| get_cats(&router, Some(("x-api-version", value)));
        assert_eq!(version("2").await, (200, "v2".into()));
        assert_eq!(version("7").await, (200, "unversioned".into()));
        assert_eq!(get_cats(&router, None).await, (200, "unversioned".into()));
    }
}

/// A guard that only the version-2 handler has.
#[injectable]
struct GuardedV2Cats;

#[controller("cats", version = "2")]
impl GuardedV2Cats {
    /// Answers version 2, behind a guard.
    #[get]
    #[use_guards(Step<'M', 1>)]
    fn list(&self) -> &'static str {
        record("handler v2");
        "v2"
    }
}

module_of!(V1GuardedV2, [V1Cats, GuardedV2Cats]);

/// VR3-f and VR-R6: the guard of the handler of version 2 does not run for a request of version 1, and does for 2.
#[tokio::test]
async fn vr3_f_the_chosen_handler_owns_the_guards() {
    let router = versioned_app::<V1GuardedV2>(VersioningOptions::header("X-API-Version")).await;
    get_cats(&router, Some(("x-api-version", "1"))).await;
    assert_eq!(take_journal(), ["handler v1"]);
    get_cats(&router, Some(("x-api-version", "2"))).await;
    assert_eq!(take_journal(), ["guard M1", "handler v2"]);
}

/// Routes with versions of their own, on a controller that has one.
#[injectable]
struct MixedController;

#[controller("mixed", version = "1")]
impl MixedController {
    /// Takes the version of the controller.
    #[get("b")]
    fn b(&self) -> &'static str {
        "b"
    }

    /// Takes its own version, which wins.
    #[get("a")]
    #[version("2")]
    fn a(&self) -> &'static str {
        "a"
    }

    /// Takes two versions.
    #[get("c")]
    #[version("1", "2")]
    fn c(&self) -> &'static str {
        "c"
    }

    /// Takes no version segment.
    #[get("n")]
    #[version(VERSION_NEUTRAL)]
    fn n(&self) -> &'static str {
        "n"
    }

    /// Takes a version and no segment.
    #[get("l")]
    #[version("3", VERSION_NEUTRAL)]
    fn l(&self) -> &'static str {
        "l"
    }
}

/// A controller without a version, and one with version 2.
#[injectable]
struct DefaultedController;

#[controller("dogs")]
impl DefaultedController {
    /// Takes the default version.
    #[get]
    fn list(&self) -> &'static str {
        "dogs"
    }
}

#[module(controllers = [MixedController, DefaultedController])]
struct UriModule;

/// Returns the status of a GET request.
async fn status_of(router: &Router, path: &str) -> u16 {
    call("GET", path).send(router).await.status.as_u16()
}

/// VR2-a, VR2-b, VR2-c (NestJS probe `ver`, `VR2`): in the path, the version of the route wins over the one of
/// the controller, a list gives a path for each version, and a neutral version gives none. A route with a
/// version and `VERSION_NEUTRAL` has both kinds of path.
#[tokio::test]
async fn vr2_versions_in_the_path() {
    let router = versioned_app::<UriModule>(VersioningOptions::uri()).await;
    for (path, status) in [
        ("/v2/mixed/a", 200),
        ("/v1/mixed/a", 404),
        ("/v1/mixed/b", 200),
        ("/v2/mixed/b", 404),
        ("/v1/mixed/c", 200),
        ("/v2/mixed/c", 200),
        ("/mixed/n", 200),
        ("/v1/mixed/n", 404),
        ("/v3/mixed/l", 200),
        ("/mixed/l", 200),
        ("/dogs", 200),
        ("/v1/dogs", 404),
    ] {
        assert_eq!(status_of(&router, path).await, status, "{path}");
    }
}

/// VR2-d, VR2-g (NestJS probe `ver`, `VR2-g`): `default_version` is the version of what declares none, and what
/// declares one keeps it.
#[tokio::test]
async fn vr2_d_the_default_version() {
    let router = versioned_app::<UriModule>(VersioningOptions::uri().default_version("1")).await;
    for (path, status) in [
        ("/v1/dogs", 200),
        ("/dogs", 404),
        ("/v2/mixed/a", 200),
        ("/v1/mixed/b", 200),
    ] {
        assert_eq!(status_of(&router, path).await, status, "{path}");
    }
}

/// VR2-e (NestJS probe `ver`, `uri prefix`): the prefix of the version is configurable, and an empty one leaves the
/// number alone.
#[tokio::test]
async fn vr2_e_the_version_prefix() {
    let empty = versioned_app::<V1Only>(VersioningOptions::uri().prefix("")).await;
    assert_eq!(status_of(&empty, "/1/cats").await, 200);
    assert_eq!(status_of(&empty, "/v1/cats").await, 404);
    let named = versioned_app::<V1Only>(VersioningOptions::uri().prefix("version-")).await;
    assert_eq!(status_of(&named, "/version-1/cats").await, 200);
    assert_eq!(status_of(&named, "/1/cats").await, 404);
}

/// VR4: the builder form of the same rules. The controller's version applies to its routes, and the route's wins.
#[tokio::test]
async fn vr4_builder_form() {
    let route = |name: &'static str| {
        RouteBuilder::get(name)
            .handler(move |_: Arc<TestController>| async move { Ok::<_, Exception>(name) })
    };
    let controller = ControllerBuilder::new("mixed")
        .version("1")
        .route(route("b"))
        .route(
            RouteBuilder::get("a")
                .version("2")
                .handler(|_: Arc<TestController>| async { Ok::<_, Exception>("a") }),
        )
        .route(
            RouteBuilder::get("l")
                .version(Version::from("3").with_neutral())
                .handler(|_: Arc<TestController>| async { Ok::<_, Exception>("l") }),
        );
    let mut app = app(controller).await;
    app.enable_versioning(VersioningOptions::uri());
    let router = start(&mut app).await;
    for (path, status) in [
        ("/v2/mixed/a", 200),
        ("/v1/mixed/a", 404),
        ("/v1/mixed/b", 200),
        ("/v3/mixed/l", 200),
        ("/mixed/l", 200),
    ] {
        assert_eq!(status_of(&router, path).await, status, "{path}");
    }
}

/// Middleware for the controllers of two versions, and for an unversioned path.
#[module(
    controllers = [V1Cats, NeutralCats],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: ["cats"] }],
)]
struct VersionedMiddlewareModule;

/// A binding for `cats` under header versioning: both versions share the path, so the middleware covers both
/// (NestJS probe `mw3`, `header versioning`, where the binding is by path).
#[module(
    controllers = [V1Cats, V2Cats],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: ["cats"] }],
)]
struct HeaderMiddlewareModule;

/// MW3-m: under header versioning a binding for a path covers the handlers of every version, and the middleware
/// runs once, before the handler that the version chose.
#[tokio::test]
async fn mw3_m_header_versions_share_the_middleware() {
    let router =
        versioned_app::<HeaderMiddlewareModule>(VersioningOptions::header("X-API-Version")).await;
    for (version, handler) in [("1", "handler v1"), ("2", "handler v2")] {
        let request = call("GET", "/cats").header("x-api-version", version);
        request.send(&router).await;
        assert_eq!(take_journal(), ["mw A GET /cats", handler], "{version}");
    }
}

/// A binding for the controller of version 2 only, under header versioning.
#[module(
    controllers = [V1Cats, V2Cats],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [V2Cats] }],
)]
struct HeaderV2MiddlewareModule;

/// MW-R3b, the rule for header versioning (recorded deviation; NestJS runs a binding for `V2Controller` whatever
/// the header says, because it matches the path): a binding for a controller of one version runs only when the
/// candidate of that version is chosen. Version 1 reaches the other controller without it, and a version that no
/// controller has is a 404 without it.
#[tokio::test]
async fn mw3_n_header_versioning_binds_to_the_chosen_candidate() {
    let router =
        versioned_app::<HeaderV2MiddlewareModule>(VersioningOptions::header("X-API-Version")).await;
    for (version, status, events) in [
        ("2", 200, vec!["mw A GET /cats", "handler v2"]),
        ("1", 200, vec!["handler v1"]),
        ("3", 404, vec![]),
    ] {
        let answer = call("GET", "/cats")
            .header("x-api-version", version)
            .send(&router)
            .await;
        assert_eq!(answer.status.as_u16(), status, "{version}");
        assert_eq!(take_journal(), events, "{version}");
    }
}

/// MW3-e and MW-R3b (NestJS probe `mw1`, last case; `mw2`): under URI versioning, a binding for `cats` runs on
/// `/v1/cats` and on `/cats`. Recorded as a deviation: NestJS runs a plain path only on the unversioned paths
/// unless `default_version` is set (probe `uri versioning, forRoutes(cats)`), so for `/v1/cats` it does not run.
#[tokio::test]
async fn mw3_e_middleware_and_versions() {
    let router = versioned_app::<VersionedMiddlewareModule>(VersioningOptions::uri()).await;
    expect_events(
        &router,
        &[
            ("GET", "/v1/cats", &["mw A GET /v1/cats", "handler v1"]),
            ("GET", "/cats", &["mw A GET /cats", "handler neutral"]),
        ],
    )
    .await;
}

/// MW3-e with a default version (NestJS probe `mw2`, `uri versioning default= 1`): a plain path covers the default
/// version and the neutral routes. Both agree here.
#[tokio::test]
async fn mw3_e2_middleware_and_the_default_version() {
    let options = VersioningOptions::uri().default_version("1");
    let router = versioned_app::<VersionedMiddlewareModule>(options).await;
    expect_events(
        &router,
        &[
            ("GET", "/v1/cats", &["mw A GET /v1/cats", "handler v1"]),
            ("GET", "/cats", &["mw A GET /cats", "handler neutral"]),
        ],
    )
    .await;
}

// ---------------------------------------------------------------------------------------------------------------
// SM1: all, options, head
// ---------------------------------------------------------------------------------------------------------------

/// A route for every method.
#[injectable]
struct AllController;

#[controller("allonly")]
impl AllController {
    /// Answers every method.
    #[all("x")]
    fn any(&self) -> &'static str {
        record("handler all");
        "all"
    }
}

/// An all-methods route and a GET route on one path, and an OPTIONS route next to a GET one.
#[injectable]
struct AllAndGetController;

#[controller("both")]
impl AllAndGetController {
    /// Answers every method.
    #[all("x")]
    fn any(&self) -> &'static str {
        "all"
    }

    /// Answers GET, which wins for GET.
    #[get("x")]
    fn one(&self) -> &'static str {
        "get"
    }

    /// Answers OPTIONS of `y`.
    #[options("y")]
    fn options(&self) -> &'static str {
        "options"
    }

    /// Answers GET of `y`.
    #[get("y")]
    fn y(&self) -> &'static str {
        "y"
    }
}

module_of!(MethodsModule, [AllController, AllAndGetController]);

/// SM1-a (NestJS probe `head`, `HEAD /cats/any` and the other methods; recorded difference SM-R1 for
/// `PROPFIND`): an all-methods route answers GET, POST, PATCH, OPTIONS and HEAD with one handler. NestJS also
/// answers `PROPFIND`, which pravel leaves to the 404.
#[tokio::test]
async fn sm1_a_all_answers_the_usual_methods() {
    let router = serve::<MethodsModule>().await;
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "HEAD"] {
        let answer = call(method, "/allonly/x").send(&router).await;
        assert_eq!(answer.status, 200, "{method}");
        assert_eq!(take_journal(), ["handler all"], "{method}");
    }
    let answer = call("PROPFIND", "/allonly/x").send(&router).await;
    assert_eq!(answer.status, 404);
    assert_eq!(take_journal(), [] as [&str; 0]);
}

/// SM1-b and SM1-c (NestJS probe `head`, `OPTIONS /cats/z`): an explicit route wins over `#[all]` for its method,
/// without a duplicate error, and `#[options]` answers OPTIONS.
#[tokio::test]
async fn sm1_b_an_explicit_route_wins_over_all() {
    let router = serve::<MethodsModule>().await;
    for (method, path, body) in [
        ("GET", "/both/x", "get"),
        ("POST", "/both/x", "all"),
        ("PATCH", "/both/x", "all"),
        ("OPTIONS", "/both/x", "all"),
        ("OPTIONS", "/both/y", "options"),
        ("GET", "/both/y", "y"),
    ] {
        let answer = call(method, path).send(&router).await;
        assert_eq!(answer.plain(), (200, body), "{method} {path}");
    }
}

/// Two `#[all]` routes on one path.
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

module_of!(TwiceModule, [TwiceController]);

/// SM1-d: two `#[all]` routes on one path fail `init` with `DuplicateRoute`, which names the method `ALL`.
#[tokio::test]
async fn sm1_d_two_all_routes_are_a_duplicate() {
    let mut app = launch::<TwiceModule>().await;
    let error = app.init().await.unwrap_err();
    assert!(matches!(error, AppError::DuplicateRoute { .. }), "{error}");
    assert_eq!(error.to_string(), "route ALL /twice/x is declared twice");
}

// ---------------------------------------------------------------------------------------------------------------
// SM2: exclusions from the global prefix
// ---------------------------------------------------------------------------------------------------------------

/// The root, a body and an id for `cats`.
#[injectable]
struct PrefixedCatsController;

#[controller("cats")]
impl PrefixedCatsController {
    /// Lists.
    #[get]
    fn list(&self) -> &'static str {
        "GET cats"
    }

    /// Creates.
    #[post]
    fn create(&self) -> &'static str {
        "POST cats"
    }

    /// Finds.
    #[get(":id")]
    fn find(&self, id: String) -> String {
        format!("GET cats/{id}")
    }
}

/// A health route for every method that matters.
#[injectable]
struct HealthController;

#[controller("health")]
impl HealthController {
    /// Answers GET.
    #[get]
    fn get(&self) -> &'static str {
        "GET health"
    }

    /// Answers POST.
    #[post]
    fn post(&self) -> &'static str {
        "POST health"
    }
}

/// A health route of version 1.
#[injectable]
struct VersionedHealthController;

#[controller("health", version = "1")]
impl VersionedHealthController {
    /// Answers GET.
    #[get]
    fn get(&self) -> &'static str {
        "health v1"
    }
}

module_of!(PrefixedModule, [PrefixedCatsController, HealthController]);
module_of!(VersionedHealthModule, [VersionedHealthController]);

/// Returns the status of a request in process.
async fn status_for(router: &Router, method: &'static str, path: &str) -> u16 {
    call(method, path).send(router).await.status.as_u16()
}

/// SM2-a (NestJS probe `ver`, `SM2-a`): `health` is left out of the prefix for every method, and `GET cats` for GET
/// and HEAD only. `POST cats` has the prefix; `GET cats/1`, which the exclusion does not name, too.
#[tokio::test]
async fn sm2_a_exclusions_from_the_prefix() {
    let mut app = launch::<PrefixedModule>().await;
    app.set_global_prefix_excluding(
        "api",
        ["health".into(), RouteInfo::new(Method::GET, "cats")],
    );
    let router = start(&mut app).await;
    for (method, path, status) in [
        ("GET", "/health", 200),
        ("POST", "/health", 201),
        ("GET", "/api/health", 404),
        ("GET", "/cats", 200),
        ("HEAD", "/cats", 200),
        ("POST", "/cats", 404),
        ("POST", "/api/cats", 201),
        ("GET", "/api/cats", 404),
        ("GET", "/api/cats/1", 200),
        ("GET", "/cats/1", 404),
    ] {
        assert_eq!(
            status_for(&router, method, path).await,
            status,
            "{method} {path}"
        );
    }
}

/// SM2-b (NestJS probe `ver`, `SM2-b version`): an excluded route keeps its version segment.
#[tokio::test]
async fn sm2_b_exclusions_and_versions() {
    let mut app = launch::<VersionedHealthModule>().await;
    app.set_global_prefix_excluding("api", ["health"])
        .enable_versioning(VersioningOptions::uri());
    let router = start(&mut app).await;
    for (path, status) in [
        ("/v1/health", 200),
        ("/api/v1/health", 404),
        ("/health", 404),
    ] {
        assert_eq!(status_for(&router, "GET", path).await, status, "{path}");
    }
}

/// SM-R4 (NestJS probe `rm`, `prefix exclusion vs route :id`): an exclusion is compared with the declared pattern
/// of the route. `pets/health` leaves out a route `pets/health` but not the route `pets/:id` that serves that path,
/// which keeps its prefix. (The exclusion of middleware, in contrast, is compared with the request, see `mw3_j`.)
#[tokio::test]
async fn sm2_c_an_exclusion_is_compared_with_the_route_pattern() {
    let mut app = launch::<ParameterRouteModule>().await;
    app.set_global_prefix_excluding("api", [RouteInfo::new(Method::GET, "pets/health")]);
    let router = start(&mut app).await;
    assert_eq!(status_for(&router, "GET", "/pets/health").await, 404);
    assert_eq!(status_for(&router, "GET", "/api/pets/health").await, 200);
    let mut app = launch::<LiteralRouteModule>().await;
    app.set_global_prefix_excluding("api", [RouteInfo::new(Method::GET, "pets/:id")]);
    let router = start(&mut app).await;
    assert_eq!(status_for(&router, "GET", "/pets/health").await, 200);
    assert_eq!(status_for(&router, "GET", "/api/pets/health").await, 404);
}

/// A module with the one route `pets/:id`.
#[module(controllers = [PetsController])]
struct ParameterRouteModule;

/// A controller with the one route `pets/health`.
#[injectable]
struct PetsHealthController;

#[controller("pets")]
impl PetsHealthController {
    /// Answers GET.
    #[get("health")]
    fn health(&self) -> &'static str {
        "health"
    }
}

/// A module with the one route `pets/health`.
#[module(controllers = [PetsHealthController])]
struct LiteralRouteModule;

// ---------------------------------------------------------------------------------------------------------------
// SM3: module paths
// ---------------------------------------------------------------------------------------------------------------

/// A controller of the admin module.
#[injectable]
struct UsersController;

#[controller("users")]
impl UsersController {
    /// Answers GET.
    #[get]
    fn list(&self) -> &'static str {
        record("handler users");
        "users"
    }
}

/// A controller of the module that the admin module imports.
#[injectable]
struct OtherController;

#[controller("other")]
impl OtherController {
    /// Answers GET.
    #[get]
    fn list(&self) -> &'static str {
        record("handler other");
        "other"
    }
}

/// A controller of the metrics module.
#[injectable]
struct CpuController;

#[controller("cpu")]
impl CpuController {
    /// Answers GET.
    #[get]
    fn list(&self) -> &'static str {
        record("handler cpu");
        "cpu"
    }
}

/// A module that the admin module imports.
#[module(controllers = [OtherController])]
struct OtherModule;

/// The admin module, with a controller of its own and an import with another.
#[module(imports = [OtherModule], controllers = [UsersController])]
struct AdminModule;

/// The metrics module.
#[module(controllers = [CpuController])]
struct MetricsModule;

/// The tree of paths of the application.
struct AppRoutes;

impl Routes for AppRoutes {
    /// `admin` for the admin module and `admin/metrics` for the metrics module.
    fn routes() -> Vec<RouteTree> {
        vec![
            RouteTree::new::<AdminModule>("admin")
                .children([RouteTree::new::<MetricsModule>("metrics")]),
        ]
    }
}

/// The application with the tree, and middleware for a path below the admin module's.
#[module(
    imports = [AdminModule, MetricsModule, RouterModule<AppRoutes>],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: ["admin/users", UsersController] }],
)]
struct RoutedModule;

/// SM3-a and SM-R6 (NestJS probe `rm`): the controllers of the admin module are served under `admin`, those of the
/// metrics module under `admin/metrics`, and those of a module that the admin module imports keep their own path.
#[tokio::test]
async fn sm3_a_module_paths() {
    let router = serve::<RoutedModule>().await;
    for (path, status) in [
        ("/admin/users", 200),
        ("/users", 404),
        ("/admin/metrics/cpu", 200),
        ("/admin/cpu", 404),
        ("/other", 200),
        ("/admin/other", 404),
    ] {
        assert_eq!(status_for(&router, "GET", path).await, status, "{path}");
    }
}

/// SM-R8 (NestJS probe `rm`, first and second case): middleware paths and controllers see the module path. A
/// binding for `admin/users` and one for `UsersController` both cover `/admin/users`, so it runs twice.
#[tokio::test]
async fn sm3_a2_middleware_sees_the_module_path() {
    let router = serve::<RoutedModule>().await;
    let (_, events) = run(&router, "GET", "/admin/users").await;
    let expected = ["mw A GET /admin/users", "handler users"];
    assert_eq!(events, expected);
    let (_, events) = run(&router, "GET", "/admin/metrics/cpu").await;
    assert_eq!(events, ["handler cpu"]);
}

/// A tree with a module that the application does not have.
struct AbsentRoutes;

impl Routes for AbsentRoutes {
    /// Names the metrics module, which `AbsentModule` does not import.
    fn routes() -> Vec<RouteTree> {
        vec![RouteTree::new::<MetricsModule>("metrics")]
    }
}

/// The module that names an absent one.
#[module(imports = [AdminModule, RouterModule<AbsentRoutes>])]
struct AbsentModule;

/// A tree that names a module twice.
struct TwiceRoutes;

impl Routes for TwiceRoutes {
    /// Names the admin module under two paths.
    fn routes() -> Vec<RouteTree> {
        vec![
            RouteTree::new::<AdminModule>("one"),
            RouteTree::new::<AdminModule>("two"),
        ]
    }
}

/// The module that names one twice.
#[module(imports = [AdminModule, RouterModule<TwiceRoutes>])]
struct NamedTwiceModule;

/// SM3-b and SM-R7 (recorded deviation: NestJS skips an absent module and keeps the last path of a module named
/// twice, `router-module.js:66-69`): both fail `init` with `InvalidRoute`, and the error names the module.
#[tokio::test]
async fn sm3_b_absent_and_repeated_modules() {
    for (error, module) in [
        (launch::<AbsentModule>().await.init().await, "MetricsModule"),
        (
            launch::<NamedTwiceModule>().await.init().await,
            "AdminModule",
        ),
    ] {
        let error = error.unwrap_err();
        assert!(matches!(error, AppError::InvalidRoute { .. }), "{error}");
        assert!(error.to_string().contains(module), "{error}");
    }
}

/// A marker for an instance of a generic module.
trait Instance: Send + Sync + 'static {}

/// First instance.
struct First;

impl Instance for First {}

/// Second instance.
struct Second;

impl Instance for Second {}

/// A controller that two instances of one module share.
#[injectable]
struct ReportsController;

#[controller("reports")]
impl ReportsController {
    /// Answers GET.
    #[get]
    fn list(&self) -> &'static str {
        "reports"
    }
}

/// A module with type parameters and one controller.
#[module(controllers = [ReportsController])]
struct ReportsModule<T: Instance>;

/// Gives each instance its own path.
struct InstanceRoutes;

impl Routes for InstanceRoutes {
    /// `a` and `b`.
    fn routes() -> Vec<RouteTree> {
        vec![
            RouteTree::new::<ReportsModule<First>>("a"),
            RouteTree::new::<ReportsModule<Second>>("b"),
        ]
    }
}

/// Imports both instances and the tree.
#[module(imports = [ReportsModule<First>, ReportsModule<Second>, RouterModule<InstanceRoutes>])]
struct InstancesModule;

/// DM5-b and SM3-c (spec 1.6, DM-R5): the same controller in two instances of a module is a duplicate route
/// without paths, and two routes with them.
#[tokio::test]
async fn sm3_c_two_instances_with_two_paths() {
    let router = serve::<InstancesModule>().await;
    for (path, status) in [("/a/reports", 200), ("/b/reports", 200), ("/reports", 404)] {
        assert_eq!(status_for(&router, "GET", path).await, status, "{path}");
    }
}

/// Imports both instances and no tree.
#[module(imports = [ReportsModule<First>, ReportsModule<Second>])]
struct UnroutedInstancesModule;

/// DM5-b: without paths the two instances declare the same route, and `init` fails.
#[tokio::test]
async fn dm5_b_two_instances_without_paths_are_a_duplicate() {
    let error = launch::<UnroutedInstancesModule>()
        .await
        .init()
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::DuplicateRoute { .. }), "{error}");
}

/// A versioned controller of a module that has a path.
#[injectable]
struct VersionedAdminController;

#[controller("cats", version = "1")]
impl VersionedAdminController {
    /// Answers GET.
    #[get]
    fn list(&self) -> &'static str {
        "admin cats"
    }
}

/// The module of the controller above.
#[module(controllers = [VersionedAdminController])]
struct VersionedAdminModule;

/// Its path.
struct VersionedAdminRoutes;

impl Routes for VersionedAdminRoutes {
    /// `admin`.
    fn routes() -> Vec<RouteTree> {
        vec![RouteTree::new::<VersionedAdminModule>("admin")]
    }
}

/// The module with the tree.
#[module(imports = [VersionedAdminModule, RouterModule<VersionedAdminRoutes>])]
struct VersionedAdminRootModule;

/// VR2-f (NestJS probe `ver`, `VR2-f`): the global prefix, then the version, then the module path, then the
/// controller: `/api/v1/admin/cats`, and not `/api/admin/v1/cats`.
#[tokio::test]
async fn vr2_f_prefix_version_and_module_path() {
    let mut app = launch::<VersionedAdminRootModule>().await;
    app.set_global_prefix("api")
        .enable_versioning(VersioningOptions::uri());
    let router = start(&mut app).await;
    for (path, status) in [
        ("/api/v1/admin/cats", 200),
        ("/api/admin/v1/cats", 404),
        ("/api/v1/cats", 404),
    ] {
        assert_eq!(status_for(&router, "GET", path).await, status, "{path}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Messages next to the HTTP features
// ---------------------------------------------------------------------------------------------------------------

/// A guard added by a decorator, for HTTP and for messages.
fn message_decorator() -> Decorators {
    Decorators::new().use_guards(Step::<'D', 1>)
}

/// A versioned controller with a message handler, which a binding of middleware names.
#[injectable]
struct MessagesController;

#[controller("msg", version = "1")]
impl MessagesController {
    /// Answers HTTP.
    #[get]
    fn http(&self) -> &'static str {
        record("handler http");
        "http"
    }

    /// Adds numbers, behind a guard from a decorator.
    #[message_pattern("sum")]
    #[apply(message_decorator())]
    async fn sum(&self, #[payload] numbers: Vec<i64>) -> i64 {
        record("handler sum");
        numbers.iter().sum()
    }
}

/// Binds middleware to the controller above.
#[module(
    controllers = [MessagesController],
    providers = [Mw<'A'>],
    middleware = [{ apply: [Mw<'A'>], for_routes: [MessagesController] }],
)]
struct MessagesModule;

/// CD3, MW6 and VR5 (NestJS: middleware is HTTP only; `@Version` is read by the HTTP router only): the decorator's
/// guard runs for the message, the middleware bound to the controller does not, and the controller's version does
/// not change the message handler, whose answer is the sum.
#[tokio::test]
async fn cd3_mw6_vr5_messages_next_to_http() {
    start_journal();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service =
        Factory::create_microservice::<MessagesModule>(TcpServer::from_listener(listener))
            .await
            .unwrap();
    let handle = service.shutdown_handle();
    let serving = tokio::spawn(service.listen());
    let mut raw = Raw::connect(address).await;
    raw.send(&request(json!("sum"), json!([1, 2, 3]))).await;
    assert_eq!(raw.read_packet().await, response(json!(6)));
    assert_eq!(take_journal(), ["guard D1", "handler sum"]);
    handle.shutdown();
    within("service stops", serving).await.unwrap().unwrap();
}

/// The same controller over HTTP: the middleware runs, and the route has the version of the controller.
#[tokio::test]
async fn cd3_mw6_the_http_side_of_the_same_controller() {
    let mut app = launch::<MessagesModule>().await;
    app.enable_versioning(VersioningOptions::uri());
    let router = start(&mut app).await;
    let (status, events) = run(&router, "GET", "/v1/msg").await;
    assert_eq!(
        (status, events),
        (
            200,
            vec!["mw A GET /v1/msg".to_owned(), "handler http".to_owned()]
        )
    );
}

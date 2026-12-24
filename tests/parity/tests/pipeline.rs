//! Order of guards, interceptors, pipes, handler and filters: rules P1 to P10.
//!
//! NestJS sources (nestjs/nest, version 12.7.4):
//! - levels: `packages/core/helpers/context-creator.ts`
//! - guards, then interceptors, then pipes: `packages/core/router/router-execution-context.ts`
//! - interceptor chain: `packages/core/interceptors/interceptors-consumer.ts` and its tests in
//!   `packages/core/test/interceptors/interceptors-consumer.spec.ts`
//! - reversed filters: `packages/core/router/router-exception-filters.ts`
//! - one filter per exception: `packages/core/exceptions/exceptions-handler.ts`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use pravel::{ContextTypeError, ParamSources, Route, RpcMessage, prelude::*};
use pravel_parity::*;
use serde::{Serialize, Serializer};
use serde_json::json;

/// Expected value of a list without events.
const NOTHING: [&str; 0] = [];

/// Starts a controller at `/x`.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("x")
}

/// Declares `GET /x` with a handler that always fails with the exception made by `make`.
fn failing<E, F>(make: F) -> Route<TestController>
where
    E: Into<Exception> + Send + 'static,
    F: Fn() -> E + Send + Sync + 'static,
{
    fail_with(RouteBuilder::get(""), make)
}

/// Finishes a route with a handler that always fails with the exception made by `make`.
fn fail_with<E, F>(route: RouteBuilder<()>, make: F) -> Route<TestController>
where
    E: Into<Exception> + Send + 'static,
    F: Fn() -> E + Send + Sync + 'static,
{
    route.handler(move |_: Arc<TestController>| {
        let error = make();
        async move { Err::<(), E>(error) }
    })
}

/// Finishes a route with one argument by a handler that records `handler`.
fn recording<P>(route: RouteBuilder<P>, log: &Log) -> Route<TestController>
where
    P: ParamSources,
    P::Output: OneArgument,
{
    let log = log.clone();
    P::Output::finish(route, log)
}

/// Argument tuples with exactly one element, to give [`recording`] one definition for every type.
trait OneArgument: Send + Sized + 'static {
    /// Adds the handler.
    fn finish<P: ParamSources<Output = Self>>(
        route: RouteBuilder<P>,
        log: Log,
    ) -> Route<TestController>;
}

impl<T: Send + 'static> OneArgument for (T,) {
    /// Adds a handler that ignores its argument.
    fn finish<P: ParamSources<Output = Self>>(
        route: RouteBuilder<P>,
        log: Log,
    ) -> Route<TestController> {
        route.handler(move |_: Arc<TestController>, _: T| {
            log.push("handler");
            async { Ok::<_, Exception>(()) }
        })
    }
}

/// Pipe that records its name and rejects every value.
struct FailingPipe {
    name: &'static str,
    log: Log,
}

impl PipeTransform for FailingPipe {
    type Output = Value;

    /// Records the name, then fails with the name as message.
    async fn transform(&self, _: Value, _: &ArgumentMetadata) -> Result<Value> {
        self.log.push(self.name);
        Err(BadRequestException::new(self.name).into())
    }
}

/// Creates a pipe that records `name` and always fails with 400.
fn failing_pipe(name: &'static str, log: &Log) -> FailingPipe {
    let log = log.clone();
    FailingPipe { name, log }
}

/// P1: guards run global, controller, method, in declaration order within a level.
#[tokio::test]
async fn p1_a_guard_order() {
    let log = Log::new();
    let route = RouteBuilder::get("")
        .use_guards(log.guard("M1"))
        .use_guards(log.guard("M2"));
    let controller = controller()
        .use_guards(log.guard("C1"))
        .use_guards(log.guard("C2"))
        .route(route.handler(log.handler()));
    let mut app = app(controller).await;
    app.use_global_guards(log.guard("G1"))
        .use_global_guards(log.guard("G2"));
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (200, "ok"));
    let expected = ["G1", "G2", "C1", "C2", "M1", "M2", "handler"];
    assert_eq!(log.events(), expected);
}

/// P1 and P4: interceptors enter global, controller, method and leave in the exact reverse order.
#[tokio::test]
async fn p1_b_interceptor_order() {
    let log = Log::new();
    let route = RouteBuilder::get("")
        .use_interceptors(log.interceptor("M1"))
        .use_interceptors(log.interceptor("M2"));
    let controller = controller()
        .use_interceptors(log.interceptor("C1"))
        .use_interceptors(log.interceptor("C2"))
        .route(route.handler(log.handler()));
    let mut app = app(controller).await;
    app.use_global_interceptors(log.interceptor("G1"))
        .use_global_interceptors(log.interceptor("G2"));
    call("GET", "/x").send(&start(&mut app).await).await;
    let names = ["G1", "G2", "C1", "C2", "M1", "M2"];
    let mut expected: Vec<String> = names.iter().map(|name| format!("{name} before")).collect();
    expected.push("handler".to_owned());
    expected.extend(names.iter().rev().map(|name| format!("{name} after")));
    assert_eq!(log.events(), expected);
}

/// P1: route-level pipes run global, controller, method, in declaration order within a level.
#[tokio::test]
async fn p1_c_pipe_order() {
    let log = Log::new();
    let route = RouteBuilder::get(":id")
        .use_pipes(log.pipe("M1"))
        .use_pipes(log.pipe("M2"))
        .params((param("id"),));
    let controller = controller()
        .use_pipes(log.pipe("C1"))
        .use_pipes(log.pipe("C2"))
        .route(recording(route, &log));
    let mut app = app(controller).await;
    app.use_global_pipes(log.pipe("G1"))
        .use_global_pipes(log.pipe("G2"));
    let answer = call("GET", "/x/7").send(&start(&mut app).await).await;
    assert_eq!(answer.status, 200);
    let expected = ["G1", "G2", "C1", "C2", "M1", "M2", "handler"];
    assert_eq!(log.events(), expected);
}

/// P1: among filters of one level, the last declared is tried first, and only one runs.
#[tokio::test]
async fn p1_d_last_declared_filter_runs() {
    let log = Log::new();
    let route = RouteBuilder::get("")
        .use_filters(log.filter::<Exception>("first"))
        .use_filters(log.filter::<Exception>("second"));
    let route = fail_with(route, NotFoundException::default);
    let router = router(controller().route(route)).await;
    assert_eq!(call("GET", "/x").send(&router).await.text(), "second");
    assert_eq!(log.events(), ["second"]);
}

/// P1 and P7: the nearest level wins: method, then controller, then global.
#[tokio::test]
async fn p1_e_filter_levels() {
    for (method, class, expected) in [(true, true, "M"), (false, true, "C"), (false, false, "G")] {
        let log = Log::new();
        let mut route = RouteBuilder::get("");
        if method {
            route = route.use_filters(log.filter::<Exception>("M"));
        }
        let mut controller = controller();
        if class {
            controller = controller.use_filters(log.filter::<Exception>("C"));
        }
        let mut app = app(controller.route(fail_with(route, NotFoundException::default))).await;
        app.use_global_filters(log.filter::<Exception>("G"));
        call("GET", "/x").send(&start(&mut app).await).await;
        assert_eq!(log.events(), [expected]);
    }
}

/// P1.1: `app_guard` components follow modules in pre-order from the root, then come `use_global_guards`.
/// NestJS: `packages/core/scanner.ts` (`addGlobalGuard`), `packages/core/application-config.ts`.
#[tokio::test]
async fn p1_f_app_guards_before_global_guards() {
    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |name, module| match name {
        'R' => {
            let routes = controller().route(RouteBuilder::get("").handler(events.handler()));
            module
                .app_guard(events.guard("root"))
                .controller(&Arc::new(TestController), routes);
        }
        _ => {
            module.app_guard(events.guard("imported"));
        }
    });
    let app = create::<Node<'R', (Arc<Node<'A'>>,)>>(setup).await;
    let mut app = app.unwrap();
    app.use_global_guards(log.guard("use_global_guards"));
    call("GET", "/x").send(&start(&mut app).await).await;
    let expected = ["root", "imported", "use_global_guards", "handler"];
    assert_eq!(log.events(), expected);
}

/// P1.1: `app_interceptor` components follow modules in pre-order from the root, then come
/// `use_global_interceptors`; the "after" parts run in reverse.
/// NestJS: `packages/core/scanner.ts` (`addGlobalInterceptor`), `packages/core/application-config.ts`.
#[tokio::test]
async fn p1_h_app_interceptors_before_global_interceptors() {
    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |name, module| match name {
        'R' => {
            let routes = controller().route(RouteBuilder::get("").handler(events.handler()));
            module
                .app_interceptor(events.interceptor("root"))
                .controller(&Arc::new(TestController), routes);
        }
        _ => {
            module.app_interceptor(events.interceptor("imported"));
        }
    });
    let app = create::<Node<'R', (Arc<Node<'A'>>,)>>(setup).await;
    let mut app = app.unwrap();
    app.use_global_interceptors(log.interceptor("use_global"));
    call("GET", "/x").send(&start(&mut app).await).await;
    let expected = [
        "root before",
        "imported before",
        "use_global before",
        "handler",
        "use_global after",
        "imported after",
        "root after",
    ];
    assert_eq!(log.events(), expected);
}

/// P1.1: `app_pipe` components follow modules in pre-order from the root, then come `use_global_pipes`.
/// NestJS: `packages/core/scanner.ts` (`addGlobalPipe`), `packages/core/application-config.ts`.
#[tokio::test]
async fn p1_i_app_pipes_before_global_pipes() {
    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |name, module| match name {
        'R' => {
            let route = RouteBuilder::get(":id").params((param("id"),));
            let routes = controller().route(recording(route, &events));
            module
                .app_pipe(events.pipe("root"))
                .controller(&Arc::new(TestController), routes);
        }
        _ => {
            module.app_pipe(events.pipe("imported"));
        }
    });
    let app = create::<Node<'R', (Arc<Node<'A'>>,)>>(setup).await;
    let mut app = app.unwrap();
    app.use_global_pipes(log.pipe("use_global_pipes"));
    call("GET", "/x/1").send(&start(&mut app).await).await;
    let expected = ["root", "imported", "use_global_pipes", "handler"];
    assert_eq!(log.events(), expected);
}

/// P1.1: filters reverse the global list, so `use_global_filters` ones are tried before `app_filter` ones.
#[tokio::test]
async fn p1_g_global_filter_before_app_filter() {
    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |_, module| {
        let routes = controller().route(failing(NotFoundException::default));
        module
            .app_filter(events.filter::<Exception>("app_filter"))
            .controller(&Arc::new(TestController), routes);
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    app.use_global_filters(log.filter::<Exception>("use_global_filters"));
    call("GET", "/x").send(&start(&mut app).await).await;
    assert_eq!(log.events(), ["use_global_filters"]);
}

/// P2: a guard returning `false` gives 403 with the body of NestJS.
/// NestJS: `FORBIDDEN_MESSAGE` in `packages/core/guards/constants.ts`.
#[tokio::test]
async fn p2_a_denied_request_is_403() {
    let route = RouteBuilder::get("").use_guards(guard(|_| Ok(false)));
    let router = router(controller().route(route.handler(Log::new().handler()))).await;
    let body = json!({ "message": "Forbidden resource", "error": "Forbidden", "statusCode": 403 });
    assert_eq!(call("GET", "/x").send(&router).await.json(), (403, body));
}

/// P2: after a guard returned `false`, later guards, interceptors, pipes and the handler do not run.
#[tokio::test]
async fn p2_b_denied_request_stops() {
    let log = Log::new();
    let events = log.clone();
    let route = RouteBuilder::get(":id")
        .use_guards(guard(move |_| {
            events.push("denying guard");
            Ok(false)
        }))
        .use_guards(log.guard("second guard"))
        .use_interceptors(log.interceptor("interceptor"))
        .use_pipes(log.pipe("pipe"))
        .params((param("id"),));
    let router = router(controller().route(recording(route, &log))).await;
    assert_eq!(call("GET", "/x/1").send(&router).await.status, 403);
    assert_eq!(log.events(), ["denying guard"]);
}

/// P3: a guard's own error decides the response, and later guards do not run.
#[tokio::test]
async fn p3_a_guard_error() {
    let log = Log::new();
    let route = RouteBuilder::get("")
        .use_guards(guard(
            |_| Err(UnauthorizedException::new("no token").into()),
        ))
        .use_guards(log.guard("second guard"))
        .handler(log.handler());
    let router = router(controller().route(route)).await;
    let body = json!({ "message": "no token", "error": "Unauthorized", "statusCode": 401 });
    assert_eq!(call("GET", "/x").send(&router).await.json(), (401, body));
    assert_eq!(log.events(), NOTHING);
}

/// P3: interceptors never see a guard error; it goes to the filters.
#[tokio::test]
async fn p3_b_guard_error_skips_interceptors() {
    let log = Log::new();
    let events = log.clone();
    let replacing = interceptor(move |_, next| {
        events.push("interceptor");
        Box::pin(async move { Ok(next.handle().await.unwrap_or(Reply::data("replaced"))) })
    });
    let route = RouteBuilder::get("")
        .use_guards(guard(|_| Err(UnauthorizedException::default().into())))
        .use_interceptors(replacing)
        .use_filters(log.filter::<UnauthorizedException>("filter"))
        .handler(log.handler());
    let router = router(controller().route(route)).await;
    let answer = call("GET", "/x").send(&router).await;
    assert_eq!(answer.plain(), (401, "filter"));
    assert_eq!(log.events(), ["filter"]);
}

/// P4: an interceptor can map the handler's data; the status is kept.
#[tokio::test]
async fn p4_a_interceptor_maps_data() {
    let wrapping = interceptor(|_, next| {
        Box::pin(async move {
            let reply = next.handle().await?;
            reply.map_data(|data| json!({ "data": data }))
        })
    });
    let route = RouteBuilder::post("")
        .use_interceptors(wrapping)
        .handler(Log::new().handler());
    let router = router(controller().route(route)).await;
    let answer = call("POST", "/x").send(&router).await;
    assert_eq!(answer.json(), (201, json!({ "data": "ok" })));
}

/// P4.1: an interceptor can replace the handler's error with a reply.
#[tokio::test]
async fn p4_b_interceptor_replaces_error() {
    let fallback = interceptor(|_, next| {
        Box::pin(async move { Ok(next.handle().await.unwrap_or(Reply::data("fallback"))) })
    });
    let route = RouteBuilder::get("").use_interceptors(fallback);
    let route = fail_with(route, NotFoundException::default);
    let router = router(controller().route(route)).await;
    let answer = call("GET", "/x").send(&router).await;
    assert_eq!(answer.plain(), (200, "fallback"));
}

/// P4.2: each `handle()` call runs pipes and handler again, with equal arguments from the cached body.
/// NestJS: "should retry a specified amount of times" in `interceptors-consumer.spec.ts`.
#[tokio::test]
async fn p4_c_handle_twice() {
    let log = Log::new();
    let events = log.clone();
    let twice = interceptor(|_, next| {
        Box::pin(async move {
            next.handle().await?;
            next.handle().await
        })
    });
    let route = RouteBuilder::post("")
        .use_interceptors(twice)
        .use_pipes(log.pipe("pipe"))
        .params((body(),))
        .handler(move |_: Arc<TestController>, body: Value| {
            events.push(format!("handler {body}"));
            async { Ok::<_, Exception>(()) }
        });
    let router = router(controller().route(route)).await;
    let answer = call("POST", "/x").json(r#"{"a":1}"#).send(&router).await;
    assert_eq!(answer.status, 201);
    let run = ["pipe", r#"handler {"a":1}"#];
    assert_eq!(log.events(), [run, run].concat());
}

/// P5: an interceptor that does not call `handle()` provides the reply; pipes and handler do not run.
#[tokio::test]
async fn p5_a_interceptor_replies_alone() {
    let log = Log::new();
    let cached = interceptor(|_, _| Box::pin(async { Ok(Reply::data("cached")) }));
    let route = RouteBuilder::get(":id")
        .use_interceptors(cached)
        .use_pipes(log.pipe("pipe"))
        .params((param("id"),));
    let router = router(controller().route(recording(route, &log))).await;
    let answer = call("GET", "/x/1").send(&router).await;
    assert_eq!(answer.plain(), (200, "cached"));
    assert_eq!(log.events(), NOTHING);
}

/// P4 and P5 together: when the controller-level interceptor does not call `handle()`, the method-level one
/// never starts, and the global one still sees the reply. NestJS: `subscribeLevel` in
/// `interceptors-consumer.ts` only reaches level `i + 1` through `handle()`.
#[tokio::test]
async fn p5_b_middle_interceptor_replies_alone() {
    let log = Log::new();
    let events = log.clone();
    let cached = interceptor(move |_, _| {
        events.push("C");
        Box::pin(async { Ok(Reply::data("cached")) })
    });
    let route = RouteBuilder::get("").use_interceptors(log.interceptor("M"));
    let controller = controller()
        .use_interceptors(cached)
        .route(route.handler(log.handler()));
    let mut app = app(controller).await;
    app.use_global_interceptors(log.interceptor("G"));
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (200, "cached"));
    assert_eq!(log.events(), ["G before", "C", "G after"]);
}

/// P6: a failing pipe answers 400 and the handler does not run.
#[tokio::test]
async fn p6_a_pipe_error() {
    let log = Log::new();
    let route = RouteBuilder::get(":id").params((param("id").pipe(ParseIntPipe),));
    let router = router(controller().route(recording(route, &log))).await;
    let answer = call("GET", "/x/abc").send(&router).await;
    let body = json!({
        "message": "Validation failed (numeric string is expected)",
        "error": "Bad Request",
        "statusCode": 400,
    });
    assert_eq!(answer.json(), (400, body));
    assert_eq!(log.events(), NOTHING);
}

/// P6: pipes run after the "before" part of every interceptor, right before the handler.
#[tokio::test]
async fn p6_b_pipes_after_interceptors() {
    let log = Log::new();
    let route = RouteBuilder::get(":id")
        .use_guards(log.guard("guard"))
        .use_interceptors(log.interceptor("M"))
        .use_pipes(log.pipe("pipe"))
        .params((param("id"),));
    let controller = controller()
        .use_interceptors(log.interceptor("C"))
        .route(recording(route, &log));
    call("GET", "/x/1").send(&router(controller).await).await;
    let expected = [
        "guard", "C before", "M before", "pipe", "handler", "M after", "C after",
    ];
    assert_eq!(log.events(), expected);
}

/// P6: a pipe error passes back through the interceptors before it reaches the filter.
#[tokio::test]
async fn p6_c_pipe_error_passes_interceptors() {
    let log = Log::new();
    let events = log.clone();
    let observing = interceptor(move |_, next| {
        let events = events.clone();
        Box::pin(async move {
            let result = next.handle().await;
            events.push(format!("interceptor saw error: {}", result.is_err()));
            result
        })
    });
    let route = RouteBuilder::get(":id")
        .use_interceptors(observing)
        .use_filters(log.filter::<BadRequestException>("filter"))
        .params((param("id").pipe(failing_pipe("pipe", &log)),));
    let router = router(controller().route(recording(route, &log))).await;
    assert_eq!(call("GET", "/x/1").send(&router).await.status, 400);
    let expected = ["pipe", "interceptor saw error: true", "filter"];
    assert_eq!(log.events(), expected);
}

/// P6: for each argument, route-level pipes run before the argument's own pipes.
#[tokio::test]
async fn p6_d_pipes_per_argument() {
    let log = Log::new();
    let own = |name, pipe| param(name).pipe(log.pipe(pipe));
    let route = RouteBuilder::get(":a/:b")
        .use_pipes(log.pipe_showing_argument("R"))
        .params((own("a", "X"), own("b", "Y")))
        .handler(|_: Arc<TestController>, _: Value, _: Value| async { Ok::<_, Exception>(()) });
    let router = router(controller().route(route)).await;
    call("GET", "/x/1/2").send(&router).await;
    assert_eq!(log.events(), ["R(a)", "X", "R(b)", "Y"]);
}

/// P6.1: arguments resolve left to right and stop at the first error.
/// Known difference: NestJS starts all of them (`Promise.all` in `router-execution-context.ts`).
#[tokio::test]
async fn p6_e_first_argument_error_wins() {
    let log = Log::new();
    let own = |name, pipe| param(name).pipe(failing_pipe(pipe, &log));
    let route = RouteBuilder::get(":a/:b")
        .params((own("a", "first"), own("b", "second")))
        .handler(|_: Arc<TestController>, _: Value, _: Value| async { Ok::<_, Exception>(()) });
    let router = router(controller().route(route)).await;
    let (status, body) = call("GET", "/x/1/2").send(&router).await.json();
    assert_eq!((status, &body["message"]), (400, &json!("first")));
    assert_eq!(log.events(), ["first"]);
}

/// P6.2: route-level pipes do not apply to headers, the context or `custom_typed` arguments.
/// NestJS excludes headers as well (`isPipeable` in `packages/core/router/router-execution-context.ts`).
/// `custom_typed` has no counterpart there; the one of `createParamDecorator` is `custom`, see P6-g.
#[tokio::test]
async fn p6_f_arguments_without_route_pipes() {
    let log = Log::new();
    let route = RouteBuilder::get("")
        .use_pipes(log.pipe("route pipe"))
        .params((header("x-a"), context(), custom_typed(|_| Ok(1_u8))))
        .handler(
            |_: Arc<TestController>, header: Value, _: ExecutionContext, custom: u8| async move {
                Ok::<_, Exception>(json!([header, custom]))
            },
        );
    let router = router(controller().route(route)).await;
    let answer = call("GET", "/x").header("x-a", "h").send(&router).await;
    assert_eq!(answer.json(), (200, json!(["h", 1])));
    assert_eq!(log.events(), NOTHING);
}

/// Pipe that records its name with the kind of the argument, and adds 1 to a number.
struct Increment {
    name: &'static str,
    log: Log,
}

impl PipeTransform for Increment {
    type Output = Value;

    /// Records the call, then returns the next number. Fails when the value is not an integer.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
        self.log.push(format!("{} {:?}", self.name, metadata.kind));
        let number = value.as_i64().ok_or_else(BadRequestException::default)?;
        Ok(json!(number + 1))
    }
}

/// P6.2: global, controller, method and own pipes all apply to a `custom` argument, as they do to a custom
/// decorator in NestJS (`isPipeable` in `packages/core/router/router-execution-context.ts` accepts its type,
/// and `pipes.concat(paramPipes)` puts its own pipes last).
#[tokio::test]
async fn p6_g_custom_argument_with_route_pipes() {
    let log = Log::new();
    let pipe = |name| {
        let log = log.clone();
        Increment { name, log }
    };
    let route = RouteBuilder::get("")
        .use_pipes(pipe("M"))
        .params((custom(|_| Ok(1)).pipe(pipe("X")),))
        .handler(|_: Arc<TestController>, value: Value| async { Ok::<_, Exception>(value) });
    let mut app = app(controller().use_pipes(pipe("C")).route(route)).await;
    app.use_global_pipes(pipe("G"));
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (200, "5"));
    assert_eq!(
        log.events(),
        ["G Custom", "C Custom", "M Custom", "X Custom"]
    );
}

/// P6.2: a header argument runs its own pipe and still skips route-level pipes.
/// NestJS has no pipes on `@Headers()` (`isPipeable` in `packages/core/router/router-execution-context.ts`).
#[tokio::test]
async fn p6_h_header_with_own_pipe() {
    let log = Log::new();
    let route = RouteBuilder::get("")
        .use_pipes(log.pipe("route pipe"))
        .params((header("x-a").pipe(ParseIntPipe),))
        .handler(|_: Arc<TestController>, value: i64| async move { Ok::<_, Exception>([value]) });
    let router = router(controller().route(route)).await;
    let valid = call("GET", "/x").header("x-a", "7").send(&router).await;
    assert_eq!(valid.json(), (200, json!([7])));
    let invalid = call("GET", "/x").header("x-a", "x").send(&router).await;
    assert_eq!(invalid.status, 400);
    assert_eq!(log.events(), NOTHING);
}

/// P7: an error answered by middleware reaches the client unchanged; no filter, not even a global one, sees it.
/// Known difference: in NestJS it reaches the global filters (`createProxy` in
/// `packages/core/middleware/middleware-module.ts`).
#[tokio::test]
async fn p7_j_middleware_error_bypasses_filters() {
    let log = Log::new();
    let route = RouteBuilder::get("").handler(log.handler());
    let mut app = app(controller().route(route)).await;
    app.use_global_filters(log.filter::<Exception>("global"));
    app.get_http_adapter_mut().unwrap().map_router(|router| {
        router.layer(axum::middleware::from_fn(
            |_: axum::extract::Request, _: axum::middleware::Next| async {
                Err::<(), _>((StatusCode::SERVICE_UNAVAILABLE, "from middleware"))
            },
        ))
    });
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (503, "from middleware"));
    assert_eq!(log.events(), NOTHING);
}

/// P7: a nearer filter on another type is skipped.
#[tokio::test]
async fn p7_a_nearest_matching_filter() {
    let log = Log::new();
    let route = RouteBuilder::get("").use_filters(log.filter::<ConflictException>("method"));
    let controller = controller()
        .use_filters(log.filter::<NotFoundException>("controller"))
        .route(fail_with(route, NotFoundException::default));
    let answer = call("GET", "/x").send(&router(controller).await).await;
    assert_eq!(answer.text(), "controller");
    assert_eq!(log.events(), ["controller"]);
}

/// P7-b (rule P7): a filter's own error goes through the global filters; a global filter that cannot catch it
/// does not run, and the default filter answers. NestJS 12.7.4 (`exceptions-handler.ts`, probe `audit-01/p4.ts`,
/// case `N:filter_throws_http`): 409 with the default body.
#[tokio::test]
async fn p7_b_failing_filter() {
    let log = Log::new();
    let replacing =
        filter(|_: &NotFoundException, _| Err(ConflictException::new("from filter").into()));
    let route = RouteBuilder::get("").use_filters(replacing);
    let mut app = app(controller().route(fail_with(route, NotFoundException::default))).await;
    app.use_global_filters(log.filter::<GoneException>("global"));
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    let body = json!({ "message": "from filter", "error": "Conflict", "statusCode": 409 });
    assert_eq!(answer.json(), (409, body));
    assert_eq!(log.events(), NOTHING);
}

/// Filter on `NotFoundException` that records `name` and fails with a `ConflictException`.
fn failing_filter(log: &Log, name: &'static str) -> impl ExceptionFilter + use<> {
    let log = log.clone();
    filter(move |_: &NotFoundException, _| {
        log.push(name);
        Err(ConflictException::new("from filter").into())
    })
}

/// P7-k (rule P7): the error of a failing method or controller filter goes
/// once through the global filters, which answer; the default filter does not run. NestJS 12.7.4 (probe
/// `audit-03/p7.ts`, cases `answers:method_filter` and `answers:controller_filter`): the filter runs, then the
/// global filter once, which answers.
#[tokio::test]
async fn p7_k_failing_filter_reaches_global_filter() {
    for level in ["method", "controller"] {
        let log = Log::new();
        let (mut controller, mut route) = (controller(), RouteBuilder::get(""));
        if level == "method" {
            route = route.use_filters(failing_filter(&log, "failing"));
        } else {
            controller = controller.use_filters(failing_filter(&log, "failing"));
        }
        let mut app = app(controller.route(fail_with(route, NotFoundException::default))).await;
        app.use_global_filters(log.filter::<ConflictException>("global"));
        let answer = call("GET", "/x").send(&start(&mut app).await).await;
        assert_eq!(answer.plain(), (409, "global"), "{level}");
        assert_eq!(log.events(), ["failing", "global"], "{level}");
    }
}

/// P7-k (rule P7): on an unknown route (`NotFoundHandler`) the global filter is the one filter that runs; when it
/// fails, its error goes once more through the global filters (so it runs twice, the second time on its own
/// error), then the default filter answers. NestJS 12.7.4 (probe `audit-03/p7.ts`, `throws:unknown`): the same two
/// runs, in the same order.
#[tokio::test]
async fn p7_k_failing_global_filter_on_unknown_route() {
    let log = Log::new();
    let events = log.clone();
    let mut app = app(controller().route(RouteBuilder::get("").handler(log.handler()))).await;
    app.use_global_filters(filter(move |exception: &Exception, _| {
        events.push(format!("global: {exception}"));
        Err(GoneException::new("from global").into())
    }));
    let answer = call("GET", "/missing").send(&start(&mut app).await).await;
    let body = json!({ "message": "from global", "error": "Gone", "statusCode": 410 });
    assert_eq!(answer.json(), (410, body));
    assert_eq!(
        log.events(),
        ["global: Cannot GET /missing", "global: from global"]
    );
}

/// P7-k (rules P7 and P10): a message host that goes through `dispatch_http` runs the filters like a request does.
/// The filter that fails ran once, its error goes on to the default filter, and the answer is that error. (Until
/// 0.6 this test called `Pipeline::dispatch`, which gave the error back to the caller; the transports do that,
/// and `rpc_exceptions.rs` covers it over a real socket.)
#[tokio::test]
async fn p7_k_rpc_dispatch_returns_filter_error() {
    let log = Log::new();
    let route = RouteBuilder::get("").use_filters(failing_filter(&log, "failing"));
    let mut app = app(controller().route(fail_with(route, NotFoundException::default))).await;
    app.init().await.unwrap();
    let answer = dispatch(&app.routes().unwrap()[0], rpc()).await;
    let body = json!({ "message": "from filter", "error": "Conflict", "statusCode": 409 });
    assert_eq!(answer.json(), (409, body));
    assert_eq!(log.events(), ["failing"]);
}

/// P7-l (rule P7): when the global filter that received the filter's error fails too, the default filter answers
/// with that last error, and the global filter ran exactly once. NestJS 12.7.4 (probe `audit-03/p7.ts`, cases
/// `throws:*`): a synchronous throw ends in Express's own 410 page, not in the JSON default filter, and an
/// `async` throw never answers (unhandled rejection).
#[tokio::test]
async fn p7_l_failing_global_filter() {
    let log = Log::new();
    let events = log.clone();
    let route = RouteBuilder::get("").use_filters(failing_filter(&log, "failing"));
    let mut app = app(controller().route(fail_with(route, NotFoundException::default))).await;
    app.use_global_filters(filter(move |_: &ConflictException, _| {
        events.push("global");
        Err(GoneException::new("from global").into())
    }));
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    let body = json!({ "message": "from global", "error": "Gone", "statusCode": 410 });
    assert_eq!(answer.json(), (410, body));
    assert_eq!(log.events(), ["failing", "global"]);
}

/// P7.1: a filter reply without a status uses the exception's status, or 500 for other errors.
/// Known difference: NestJS sets the route's success status after the guards (`setStatus` in
/// `router-execution-context.ts`), and nothing resets it before the filter runs.
#[tokio::test]
async fn p7_c_filter_without_status() {
    let log = Log::new();
    let controller = controller()
        .use_filters(log.filter::<Exception>("caught"))
        .route(failing(NotFoundException::default))
        .route(fail_with(RouteBuilder::get("io"), || io::Error::other("x")));
    let router = router(controller).await;
    let http = call("GET", "/x").send(&router).await;
    assert_eq!(http.plain(), (404, "caught"));
    let other = call("GET", "/x/io").send(&router).await;
    assert_eq!(other.plain(), (500, "caught"));
}

/// P7.2: an unknown route passes through global filters only; guards and interceptors do not run.
#[tokio::test]
async fn p7_d_unknown_route() {
    let log = Log::new();
    let events = log.clone();
    let controller = controller()
        .use_filters(log.filter::<Exception>("controller filter"))
        .route(RouteBuilder::get("").handler(log.handler()));
    let mut app = app(controller).await;
    app.use_global_guards(log.guard("guard"))
        .use_global_interceptors(log.interceptor("interceptor"))
        .use_global_filters(filter(move |exception: &Exception, _| {
            events.push(format!("filter: {exception}"));
            Ok(Reply::empty())
        }));
    let answer = call("GET", "/missing").send(&start(&mut app).await).await;
    assert_eq!(answer.status, 404);
    assert_eq!(log.events(), ["filter: Cannot GET /missing"]);
}

/// Value that cannot be serialized.
struct Unserializable;

impl Serialize for Unserializable {
    /// Always fails.
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("cannot serialize"))
    }
}

/// P7.3: an error while serializing the reply goes to the filters like a handler error.
#[tokio::test]
async fn p7_e_serialization_error() {
    let log = Log::new();
    let events = log.clone();
    let route = RouteBuilder::get("")
        .use_filters(filter(move |exception: &Exception, _| {
            events.push(exception.to_string());
            Ok(Reply::data("caught"))
        }))
        .handler(|_: Arc<TestController>| async { Ok::<_, Exception>(Unserializable) });
    let router = router(controller().route(route)).await;
    let answer = call("GET", "/x").send(&router).await;
    assert_eq!(answer.plain(), (500, "caught"));
    assert_eq!(log.events(), ["cannot serialize"]);
}

/// Filter for two unrelated types (`@Catch(NotFoundException, ConflictException)`).
struct TwoTypes;

impl ExceptionFilter for TwoTypes {
    type Exception = Exception;

    /// Selects the two types.
    fn matches(&self, exception: &Exception) -> bool {
        exception.downcast_ref::<NotFoundException>().is_some()
            || exception.downcast_ref::<ConflictException>().is_some()
    }

    /// Answers with a fixed text.
    async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
        Ok(Reply::data("caught"))
    }
}

/// P7: overriding `matches` makes one filter catch several types, and only those.
#[tokio::test]
async fn p7_f_filter_for_two_types() {
    let controller = controller()
        .use_filters(TwoTypes)
        .route(fail_with(
            RouteBuilder::get("a"),
            NotFoundException::default,
        ))
        .route(fail_with(
            RouteBuilder::get("b"),
            ConflictException::default,
        ))
        .route(fail_with(RouteBuilder::get("c"), GoneException::default));
    let router = router(controller).await;
    for (path, caught) in [("/x/a", true), ("/x/b", true), ("/x/c", false)] {
        let answer = call("GET", path).send(&router).await;
        assert_eq!(answer.text() == "caught", caught, "{path}");
    }
}

/// P7-g (rule P7.4): a path parameter that is not valid UTF-8 gives a 400 through the global filters only;
/// the method filter and the guard do not run. NestJS 12.7.4 (probe `audit-01/p4.ts`, `G:decode_route_filter`).
#[tokio::test]
async fn p7_g_undecodable_path_parameter() {
    let log = Log::new();
    let route = RouteBuilder::get(":id")
        .use_guards(log.guard("guard"))
        .use_filters(log.filter::<Exception>("method"))
        .params((param("id"),));
    let mut app = app(controller().route(recording(route, &log))).await;
    let events = log.clone();
    app.use_global_filters(filter(move |exception: &Exception, _| {
        let status = exception.as_http().unwrap().get_status().as_u16();
        events.push(format!("global {status}"));
        Ok(Reply::data("caught"))
    }));
    let answer = call("GET", "/x/%FF").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (400, "caught"));
    assert_eq!(log.events(), ["global 400"]);
}

/// P8: without a matching filter, an HTTP exception becomes its own response.
#[tokio::test]
async fn p8_a_default_filter_http() {
    let router = router(controller().route(failing(|| NotFoundException::new("no cat")))).await;
    let body = json!({ "message": "no cat", "error": "Not Found", "statusCode": 404 });
    assert_eq!(call("GET", "/x").send(&router).await.json(), (404, body));
}

/// P8 and E2: without a matching filter, any other error becomes an opaque 500.
/// NestJS: `packages/core/exceptions/base-exception-filter.ts`.
#[tokio::test]
async fn p8_b_default_filter_other_errors() {
    let router = router(controller().route(failing(|| io::Error::other("secret")))).await;
    let answer = call("GET", "/x").send(&router).await;
    let body = json!({ "statusCode": 500, "message": "Internal server error" });
    assert_eq!(answer.json(), (500, body));
    assert!(!answer.text().contains("secret"));
}

/// Service shared by a module and its global guard.
struct Counter(AtomicUsize);

/// Guard with an injected dependency.
struct CountingGuard(Arc<Counter>);

impl CanActivate for CountingGuard {
    /// Counts the request in the injected service, then allows it.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// Module that injects its service into an `app_guard` and exports it.
struct CounterModule(Arc<Counter>);

impl Module for CounterModule {
    type Imports = ();

    /// Creates the service.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(Arc::new(Counter(AtomicUsize::new(0)))))
    }

    /// Registers the guard with the module's service, and a route.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        let routes = controller().route(RouteBuilder::get("").handler(Log::new().handler()));
        module
            .app_guard(CountingGuard(self.0.clone()))
            .controller(&Arc::new(TestController), routes);
    }
}

impl Export<Counter> for CounterModule {
    /// Hands out the shared service.
    fn export(&self) -> Arc<Counter> {
        self.0.clone()
    }
}

/// P9: an `app_guard` receives the module's shared instance of a service.
#[tokio::test]
async fn p9_a_app_guard_with_dependency() {
    let mut app = Factory::create::<CounterModule>().await.unwrap();
    let router = start(&mut app).await;
    call("GET", "/x").send(&router).await;
    call("GET", "/x").send(&router).await;
    let counter: Arc<Counter> = app.get();
    assert_eq!(counter.0.load(Ordering::SeqCst), 2);
}

/// P9: global components registered after `init` have no effect.
#[tokio::test]
async fn p9_b_global_guard_after_init() {
    let route = RouteBuilder::get("").handler(Log::new().handler());
    let mut app = app(controller().route(route)).await;
    app.init().await.unwrap();
    app.use_global_guards(guard(|_| Ok(false)));
    let answer = call("GET", "/x").send(&start(&mut app).await).await;
    assert_eq!(answer.status, 200);
}

/// P9: `set_global_prefix` after `init` does not move the routes.
#[tokio::test]
async fn p9_c_prefix_after_init() {
    let route = RouteBuilder::get("").handler(Log::new().handler());
    let mut app = app(controller().route(route)).await;
    app.init().await.unwrap();
    app.set_global_prefix("api");
    let router = start(&mut app).await;
    assert_eq!(call("GET", "/x").send(&router).await.status, 200);
    assert_eq!(call("GET", "/api/x").send(&router).await.status, 404);
}

/// P9: `set_body_limit` after `init` keeps the previous limit.
#[tokio::test]
async fn p9_d_body_limit_after_init() {
    let route = RouteBuilder::post("")
        .params((body(),))
        .handler(|_: Arc<TestController>, body: Value| async { Ok::<_, Exception>(body) });
    let mut app = app(controller().route(route)).await;
    app.init().await.unwrap();
    app.set_body_limit(1);
    let router = start(&mut app).await;
    let answer = call("POST", "/x").json("[1,2]").send(&router).await;
    assert_eq!(answer.json(), (201, json!([1, 2])));
}

/// Creates the host of an RPC message.
fn rpc() -> ArgumentsHost {
    ArgumentsHost::rpc(RpcMessage::new("cats.find", json!({ "id": 1 })))
}

/// P10: one pipeline gives the same event order for HTTP and RPC; the context tells them apart.
#[tokio::test]
async fn p10_a_rpc_runs_the_same_pipeline() {
    let log = Log::new();
    let events = log.clone();
    let route = RouteBuilder::get("")
        .use_guards(log.guard("guard"))
        .use_interceptors(log.interceptor("I"))
        .params((context(),))
        .handler(move |_: Arc<TestController>, ctx: ExecutionContext| {
            events.push(format!("handler {:?}", ctx.get_type()));
            async { Ok::<_, Exception>("done") }
        });
    let mut app = app(controller().route(route)).await;
    let router = start(&mut app).await;
    let expected = |handler| ["guard", "I before", handler, "I after"];

    call("GET", "/x").send(&router).await;
    assert_eq!(log.take(), expected("handler Http"));

    let answer = dispatch(&app.routes().unwrap()[0], rpc()).await;
    assert_eq!(answer.plain(), (200, "done"));
    assert_eq!(log.take(), expected("handler Rpc"));
}

/// P10: an exception that no filter takes is answered by the default filter, with the status of the exception, also
/// when the host is a message. The transports see it as an error instead (`rpc_exceptions.rs`).
#[tokio::test]
async fn p10_b_rpc_unhandled_exception() {
    let mut app = app(controller().route(failing(|| ConflictException::new("taken")))).await;
    app.init().await.unwrap();
    let answer = dispatch(&app.routes().unwrap()[0], rpc()).await;
    let body = json!({ "message": "taken", "error": "Conflict", "statusCode": 409 });
    assert_eq!(answer.json(), (409, body));
}

/// P10: asking an RPC context for its HTTP view is an error, not a panic. A global filter for `ContextTypeError`
/// shows that this is the error that came out of the guard, and the handler did not run.
#[tokio::test]
async fn p10_c_wrong_context_view() {
    let log = Log::new();
    let events = log.clone();
    let http_only = guard(|ctx| Ok(ctx.switch_to_http()?.get_request().method() == "GET"));
    let route = RouteBuilder::get("").use_guards(http_only);
    let mut app = app(controller().route(route.handler(log.handler()))).await;
    app.use_global_filters(filter(move |_: &ContextTypeError, _| {
        events.push("context type error");
        Ok(Reply::data("wrong view"))
    }));
    app.init().await.unwrap();
    let answer = dispatch(&app.routes().unwrap()[0], rpc()).await;
    assert_eq!(answer.plain().1, "wrong view");
    assert_eq!(log.events(), ["context type error"]);
}

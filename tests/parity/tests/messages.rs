//! Handlers of messages: rules MP3, MP5, MP6 and MP8. Each test sends raw frames, so the codec of pravel is not
//! on the path of the answer.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/microservices/context/rpc-context-creator.ts` (the same
//! order of guards, interceptors and pipes as HTTP), `packages/microservices/server/server.ts` (`getHandlerByPattern`)
//! and `packages/microservices/utils/transform-pattern.utils.ts`. Pattern lookup was also run against a NestJS 12.7.4
//! service on 2026-12-22.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use pravel::{HttpResponse, Route, RouteTrigger, TransportTrigger, prelude::*};
use pravel_parity::*;
use serde::{Serialize, Serializer};
use serde_json::{Value as Json, json};

/// A controller named `x` with the given routes.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("x")
}

/// MP3: a pattern that looks like JSON but is not is an ordinary text. NestJS ran `{not json` in `server.ts`'s
/// lookup the same way: the text is used as it is.
#[tokio::test]
async fn mp3_c_text_that_is_not_json() {
    let route = message_pattern("{not json")
        .handler(|_: Arc<TestController>| async { Ok::<_, Exception>("found") });
    let service = serve_routes(controller().route(route)).await;
    let answer = service.ask(json!("{not json"), Json::Null).await;
    assert_eq!(answer, response(json!("found")));
    service.stop().await.unwrap();
}

/// Declares the guards, interceptors and pipes of the controller and the route, and a handler with one argument.
/// The same code builds the route of HTTP and of a message, so that only the trigger differs.
fn enhanced<K: RouteTrigger, A: ParamSource<Output = Value>>(
    log: &Log,
    route: RouteBuilder<(), K>,
    argument: A,
) -> ControllerBuilder<TestController> {
    let events = log.clone();
    let route = route
        .use_guards(log.guard("M guard"))
        .use_interceptors(log.interceptor("M"))
        .use_pipes(log.pipe("M pipe"))
        .params((argument,))
        .handler(move |_: Arc<TestController>, _: Value| {
            events.push("handler");
            async { Ok::<_, Exception>("ok") }
        });
    controller()
        .use_guards(log.guard("C guard"))
        .use_interceptors(log.interceptor("C"))
        .use_pipes(log.pipe("C pipe"))
        .route(route)
}

/// MP5, P1, P4 and P6: the same enhancers at the three levels give the same events on an HTTP route and on a
/// message handler, and the order is that of NestJS.
#[tokio::test]
async fn mp5_a_same_events_as_http() {
    let expected = [
        "G guard", "C guard", "M guard", "G before", "C before", "M before", "G pipe", "C pipe",
        "M pipe", "own", "handler", "M after", "C after", "G after",
    ];

    let http_log = Log::new();
    let own = body().pipe(http_log.pipe("own"));
    let mut app = app(enhanced(&http_log, RouteBuilder::post(""), own)).await;
    app.use_global_guards(http_log.guard("G guard"))
        .use_global_interceptors(http_log.interceptor("G"))
        .use_global_pipes(http_log.pipe("G pipe"));
    let router = start(&mut app).await;
    let answer = call("POST", "/x").json(r#"{"a":1}"#).send(&router).await;
    assert_eq!(answer.status, 201);
    assert_eq!(http_log.events(), expected);

    let log = Log::new();
    let own = payload().pipe(log.pipe("own"));
    let routes = enhanced(&log, message_pattern("p"), own);
    let globals = log.clone();
    let service = start_service(
        routes_setup(routes),
        |server| server,
        |app| {
            app.use_global_guards(globals.guard("G guard"))
                .use_global_interceptors(globals.interceptor("G"))
                .use_global_pipes(globals.pipe("G pipe"));
        },
    )
    .await;
    assert_eq!(
        service.ask(json!("p"), json!({ "a": 1 })).await,
        response(json!("ok"))
    );
    assert_eq!(log.events(), expected);
    service.stop().await.unwrap();
}

/// Metadata of the handler and of the controller.
static ROLE: MetadataKey<&str> = MetadataKey::new("role");

/// Controller whose handler is named after its method.
struct RolesController;

impl RolesController {
    /// Answers with a text.
    async fn check(self: Arc<Self>) -> Result<&'static str> {
        Ok("checked")
    }
}

impl Controller for RolesController {
    type Injectables = (Arc<Log>,);

    /// Declares one message handler with a guard that records what the context tells.
    fn routes((log,): Self::Injectables) -> ControllerBuilder<Self> {
        let guard = guard(move |ctx| {
            let handler = Reflector.get(&ROLE, ctx.get_handler()).copied();
            let class = Reflector.get(&ROLE, ctx.get_class()).copied();
            let pattern = ctx.switch_to_rpc()?.get_pattern().to_owned();
            log.push(format!(
                "{:?} {} {} {handler:?} {class:?} {pattern}",
                ctx.get_type(),
                ctx.get_handler().name(),
                ctx.get_class().name(),
            ));
            Ok(true)
        });
        let route = message_pattern(json!({ "b": 1, "a": "x" }))
            .set_metadata(&ROLE, "for the handler")
            .use_guards(guard)
            .handler(Self::check);
        ControllerBuilder::new("")
            .set_metadata(&ROLE, "for the class")
            .route(route)
    }
}

/// MP5: in a message handler `get_type()` is `Rpc`, handler and class have their names and metadata, and
/// `get_pattern()` is the normalised route of the pattern, whatever the key order of the request.
#[tokio::test]
async fn mp5_b_context_of_a_message() {
    let log = Log::new();
    let events = Arc::new(log.clone());
    let setup = Setup::new(move |_, module| {
        module.controller(&Arc::new(RolesController), (events.clone(),));
    });
    let service = start_service(setup, |server| server, |_| {}).await;
    let answer = service.ask(json!({ "a": "x", "b": 1 }), Json::Null).await;
    assert_eq!(answer, response(json!("checked")));
    let expected = r#"Rpc check RolesController Some("for the handler") Some("for the class") {"a":"x","b":1}"#;
    assert_eq!(log.events(), [expected]);
    service.stop().await.unwrap();
}

/// Pipe that records the kind and the argument name of what it receives.
struct KindPipe(Log);

impl PipeTransform for KindPipe {
    type Output = Value;

    /// Records `<kind> <name>`, or `<kind> -` without a name, and returns the value unchanged.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
        let name = metadata.data.as_deref().unwrap_or("-");
        self.0.push(format!("{:?} {name}", metadata.kind));
        Ok(value)
    }
}

/// MP5: a payload has the pipe type `Body`, with the field name for `payload_field`; no pipe runs on the context.
/// NestJS: `rpc-context-creator.ts` maps `@Payload()` to `RpcParamtype.PAYLOAD`, whose pipe type is `body`.
/// Known difference: NestJS runs pipes on `@Ctx()` too.
#[tokio::test]
async fn mp5_c_metadata_of_arguments() {
    let log = Log::new();
    let route = message_pattern("p")
        .use_pipes(KindPipe(log.clone()))
        .params((payload(), payload_field("id"), rpc_context::<TcpContext>()))
        .handler(
            |_: Arc<TestController>, whole: Value, id: Value, context: TcpContext| async move {
                Ok::<_, Exception>(json!([whole, id, context.get_pattern()]))
            },
        );
    let service = serve_routes(controller().route(route)).await;
    let answer = service.ask(json!("p"), json!({ "id": 5 })).await;
    assert_eq!(answer, response(json!([{ "id": 5 }, 5, "p"])));
    assert_eq!(log.events(), ["Body -", "Body id"]);
    service.stop().await.unwrap();
}

/// P4-a on a message: an interceptor that maps the data changes the response.
#[tokio::test]
async fn mp5_d_interceptor_maps_data() {
    let wrapping = interceptor(|_, next| {
        Box::pin(async move {
            let reply = next.handle().await?;
            reply.map_data(|data| json!({ "data": data }))
        })
    });
    let route = message_pattern("p")
        .use_interceptors(wrapping)
        .handler(Log::new().handler());
    let service = serve_routes(controller().route(route)).await;
    let answer = service.ask(json!("p"), Json::Null).await;
    assert_eq!(answer, response(json!({ "data": "ok" })));
    service.stop().await.unwrap();
}

/// Finishes a route with a payload argument by a handler that records `handler <payload>`.
fn recording(route: RouteBuilder<(), TransportTrigger>, log: &Log) -> Route<TestController> {
    let events = log.clone();
    route
        .params((payload(),))
        .handler(move |_: Arc<TestController>, data: Value| {
            events.push(format!("handler {data}"));
            async { Ok::<_, Exception>("done") }
        })
}

/// P5-a on a message: an interceptor that does not call `handle()` answers alone; the pipe and the handler do not
/// run.
#[tokio::test]
async fn mp5_d_interceptor_replies_alone() {
    let log = Log::new();
    let cached = interceptor(|_, _| Box::pin(async { Ok(Reply::data("cached")) }));
    let route = message_pattern("p")
        .use_interceptors(cached)
        .use_pipes(log.pipe("pipe"));
    let service = serve_routes(controller().route(recording(route, &log))).await;
    assert_eq!(
        service.ask(json!("p"), json!(1)).await,
        response(json!("cached"))
    );
    assert_eq!(log.events(), [] as [&str; 0]);
    service.stop().await.unwrap();
}

/// P4-c on a message: an interceptor that calls `handle()` twice runs the pipes and the handler twice, with the
/// same payload.
#[tokio::test]
async fn mp5_d_interceptor_handles_twice() {
    let log = Log::new();
    let twice = interceptor(|_, next| {
        Box::pin(async move {
            next.handle().await?;
            next.handle().await
        })
    });
    let route = message_pattern("p")
        .use_interceptors(twice)
        .use_pipes(log.pipe("pipe"));
    let service = serve_routes(controller().route(recording(route, &log))).await;
    assert_eq!(
        service.ask(json!("p"), json!({ "a": 1 })).await,
        response(json!("done"))
    );
    let run = ["pipe", r#"handler {"a":1}"#];
    assert_eq!(log.events(), [run, run].concat());
    service.stop().await.unwrap();
}

/// Counts how often a request passed the guard.
struct Hits(AtomicUsize);

/// Guard of [`Shared`] that counts.
struct CountingGuard(Arc<Hits>);

impl CanActivate for CountingGuard {
    /// Counts and allows.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// Controller with an HTTP route and a message handler that share a guard and a service.
struct Shared {
    hits: Arc<Hits>,
}

impl Shared {
    /// Returns the address of the controller instance and the number of calls that passed the guard.
    async fn who(self: Arc<Self>) -> Result<[usize; 2]> {
        let instance = Arc::as_ptr(&self) as usize;
        Ok([instance, self.hits.0.load(Ordering::SeqCst)])
    }
}

impl Controller for Shared {
    type Injectables = (Arc<CountingGuard>,);

    /// Declares `GET /shared/who` and the message `who` with one guard.
    fn routes((guard,): Self::Injectables) -> ControllerBuilder<Self> {
        ControllerBuilder::new("shared")
            .use_guards(guard)
            .route(RouteBuilder::get("who").handler(Self::who))
            .route(message_pattern("who").handler(Self::who))
    }
}

/// Module of [`Shared`].
struct SharedModule {
    guard: Arc<CountingGuard>,
    controller: Arc<Shared>,
}

impl Module for SharedModule {
    type Imports = ();

    /// Creates the service, the guard and the controller once.
    async fn create((): ()) -> Result<Self> {
        let hits = Arc::new(Hits(AtomicUsize::new(0)));
        Ok(Self {
            guard: Arc::new(CountingGuard(hits.clone())),
            controller: Arc::new(Shared { hits }),
        })
    }

    /// Declares the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.controller, (self.guard.clone(),));
    }
}

/// MP5-f: one controller with HTTP routes and message handlers: both are served, by one instance, behind the
/// same guard instance.
#[tokio::test]
async fn mp5_f_one_controller_both_kinds() {
    let hybrid = start_hybrid::<SharedModule>(Setup::new(|_, _| {}), |app, server| {
        app.connect_microservice(server);
    })
    .await;
    let (status, body) = hybrid.get("/shared/who").await;
    assert_eq!(status, 200);
    let http: [usize; 2] = serde_json::from_str(&body).unwrap();
    let mut raw = hybrid.raw().await;
    raw.send(&request(json!("who"), Json::Null)).await;
    let message: [usize; 2] =
        serde_json::from_value(raw.read_packet().await["response"].clone()).unwrap();
    assert_eq!(http[0], message[0], "one instance of the controller");
    assert_eq!([http[1], message[1]], [1, 2], "one guard, counting both");
    hybrid.stop().await.unwrap();
}

/// Value that cannot be serialized.
struct Unserializable;

impl Serialize for Unserializable {
    /// Always fails.
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("cannot serialize"))
    }
}

/// MP6 and RX2: a handler that returns `Reply::http`, and one whose data cannot be serialized, give the caller
/// "Internal server error", and the connection still works afterwards.
#[tokio::test]
async fn mp6_b_unsendable_replies() {
    let streaming = message_pattern("http").handler(|_: Arc<TestController>| async {
        let response = HttpResponse::new(Default::default());
        Ok::<_, Exception>(Reply::http(response))
    });
    let broken = message_pattern("broken")
        .handler(|_: Arc<TestController>| async { Ok::<_, Exception>(Unserializable) });
    let fine = message_pattern("fine").handler(Log::new().handler());
    let service = serve_routes(controller().route(streaming).route(broken).route(fine)).await;
    let mut raw = service.raw().await;
    for pattern in ["http", "broken"] {
        raw.send(&request(json!(pattern), Json::Null)).await;
        assert_eq!(raw.read_packet().await, internal_error(), "{pattern}");
    }
    raw.send(&request(json!("fine"), Json::Null)).await;
    assert_eq!(raw.read_packet().await, response(json!("ok")));
    service.stop().await.unwrap();
}

/// MP8: an HTTP application that declares message handlers and connects no microservice logs one warning with
/// their number, and serves HTTP.
#[tokio::test]
async fn mp8_a_unserved_handlers_are_announced() {
    let log = Log::new();
    let logs = Log::new();
    let _guard = Recorder::install(&logs);
    let routes = controller()
        .route(RouteBuilder::get("h").handler(log.handler()))
        .route(message_pattern("a").handler(log.handler()))
        .route(event_pattern("b").handler(log.handler()));
    let router = router(routes).await;
    let answer = call("GET", "/x/h").send(&router).await;
    assert_eq!(answer.plain(), (200, "ok"));
    let warnings: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|line| line.starts_with("WARN"))
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("2 handlers"), "{warnings:?}");
    assert_eq!(log.events(), ["handler"], "only the HTTP handler ran");
}

/// P2 on a message: after a guard returned `false`, the later guard, the interceptor, the pipe and the handler do
/// not run.
#[tokio::test]
async fn p2_on_a_message_a_rejection_stops_everything() {
    let log = Log::new();
    let events = log.clone();
    let route = message_pattern("p")
        .use_guards(guard(move |_| {
            events.push("denying guard");
            Ok(false)
        }))
        .use_guards(log.guard("second guard"))
        .use_interceptors(log.interceptor("interceptor"))
        .use_pipes(log.pipe("pipe"));
    let service = serve_routes(controller().route(recording(route, &log))).await;
    let answer = service.ask(json!("p"), json!(1)).await;
    assert_eq!(
        answer,
        failure(json!({ "status": "error", "message": "Forbidden resource" }))
    );
    assert_eq!(log.events(), ["denying guard"]);
    service.stop().await.unwrap();
}

/// P3 on a message: an error of a guard goes to the filter, and the later guards do not run.
#[tokio::test]
async fn p3_on_a_message_a_guard_error_reaches_the_filter() {
    let log = Log::new();
    let route = message_pattern("p")
        .use_guards(guard(|_| Err(UnauthorizedException::default().into())))
        .use_guards(log.guard("second guard"))
        .use_filters(log.filter::<UnauthorizedException>("filter"));
    let service = serve_routes(controller().route(recording(route, &log))).await;
    assert_eq!(
        service.ask(json!("p"), json!(1)).await,
        response(json!("filter"))
    );
    assert_eq!(log.events(), ["filter"]);
    service.stop().await.unwrap();
}

/// P6 on a message: a failing pipe skips the handler, and the error passes the interceptors before it reaches the
/// filter.
#[tokio::test]
async fn p6_on_a_message_a_failing_pipe_skips_the_handler() {
    let log = Log::new();
    let route = message_pattern("p")
        .use_interceptors(log.interceptor("I"))
        .use_pipes(log.pipe("pipe"))
        .use_filters(log.filter::<BadRequestException>("filter"));
    let route = route
        .params((payload().pipe(Reject),))
        .handler(|_: Arc<TestController>, _: Value| async { Ok::<_, Exception>("never") });
    let service = serve_routes(controller().route(route)).await;
    assert_eq!(
        service.ask(json!("p"), json!(1)).await,
        response(json!("filter"))
    );
    assert_eq!(log.events(), ["I before", "pipe", "I after", "filter"]);
    service.stop().await.unwrap();
}

/// Pipe that rejects every value.
struct Reject;

impl PipeTransform for Reject {
    type Output = Value;

    /// Fails with a 400.
    async fn transform(&self, _: Value, _: &ArgumentMetadata) -> Result<Value> {
        Err(BadRequestException::new("rejected").into())
    }
}

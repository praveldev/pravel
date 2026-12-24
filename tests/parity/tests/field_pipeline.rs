//! Rules P1 to P10 and L1 to L3 with classes whose fields are injected: `#[injectable]` on the struct (W4), no `new`.
//! Every controller, guard, interceptor, pipe, filter and provider here holds its dependencies as fields.
//!
//! The expected orders are those of `pipeline.rs`, `lifecycle.rs` and `shutdown.rs`, where the NestJS sources are
//! listed. A class with a constructor and one without behave alike in NestJS: `packages/core/injector/injector.ts`
//! creates both with `new metatype(...instances)`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{io, net::SocketAddr, sync::Mutex};

use pravel::{RpcMessage, ShutdownHandle, prelude::*};
use pravel_parity::*;
use serde_json::json;
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

/// Expected value of a list without events.
const NOTHING: [&str; 0] = [];

/// List of events shared by the classes of one application. It is the only class here with a constructor.
#[derive(Default)]
struct Trace(Mutex<Vec<String>>);

#[injectable]
impl Trace {
    /// Creates an empty list.
    fn new() -> Self {
        Self::default()
    }
}

impl Trace {
    /// Appends an event.
    fn push(&self, event: impl Into<String>) {
        self.0.lock().unwrap().push(event.into());
    }

    /// Returns the events recorded so far and empties the list.
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

/// Returns the events of the given kinds, in order.
fn only(events: &[String], kinds: &[&str]) -> Vec<String> {
    let wanted = |event: &&String| kinds.iter().any(|kind| event.starts_with(kind));
    events.iter().filter(wanted).cloned().collect()
}

/// Sends `GET <path>` to a new application of `M`. Returns the answer and the events of the request.
async fn get<M: Module + Export<Trace>>(path: &str) -> (Answer, Vec<String>) {
    let mut app = launch::<M>().await;
    let router = start(&mut app).await;
    let answer = call("GET", path).send(&router).await;
    (answer, app.get::<Trace>().take())
}

/// Guard, interceptor, pipe and catch-all filter that records its kind and its name in the injected list.
#[injectable]
struct Mark<const LEVEL: char, const N: u8> {
    trace: Arc<Trace>,
}

impl<const LEVEL: char, const N: u8> CanActivate for Mark<LEVEL, N> {
    /// Records `guard <name>` and allows the request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        self.trace.push(format!("guard {LEVEL}{N}"));
        Ok(true)
    }
}

impl<const LEVEL: char, const N: u8> Interceptor for Mark<LEVEL, N> {
    /// Records `before <name>` and `after <name>` around the inner steps. Fails when they fail.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        self.trace.push(format!("before {LEVEL}{N}"));
        let reply = next.handle().await;
        self.trace.push(format!("after {LEVEL}{N}"));
        reply
    }
}

impl<const LEVEL: char, const N: u8> PipeTransform for Mark<LEVEL, N> {
    type Output = Value;

    /// Records `pipe <name>` and returns the value unchanged.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        self.trace.push(format!("pipe {LEVEL}{N}"));
        Ok(value)
    }
}

impl<const LEVEL: char, const N: u8> ExceptionFilter for Mark<LEVEL, N> {
    type Exception = Exception;

    /// Records `filter <name>` and answers with it, without a status.
    async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
        self.trace.push(format!("filter {LEVEL}{N}"));
        Ok(Reply::data(format!("filter {LEVEL}{N}")))
    }
}

/// Uses two enhancers of every kind at both of its levels.
#[injectable]
struct Flow {
    trace: Arc<Trace>,
}

#[controller("flow")]
#[use_guards(Mark<'C', 1>, Mark<'C', 2>)]
#[use_interceptors(Mark<'C', 1>, Mark<'C', 2>)]
#[use_pipes(Mark<'C', 1>, Mark<'C', 2>)]
#[use_filters(Mark<'C', 1>, Mark<'C', 2>)]
impl Flow {
    /// Records the call.
    #[get("ok/:id")]
    #[use_guards(Mark<'M', 1>, Mark<'M', 2>)]
    #[use_interceptors(Mark<'M', 1>, Mark<'M', 2>)]
    #[use_pipes(Mark<'M', 1>, Mark<'M', 2>)]
    fn ok(&self, #[param("id", Mark<'P', 1>, Mark<'P', 2>)] id: Value) -> Value {
        self.trace.push("handler");
        id
    }

    /// Fails, with two filters of its own.
    #[get("method-filters")]
    #[use_filters(Mark<'M', 1>, Mark<'M', 2>)]
    fn method_filters(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }

    /// Fails without a filter of its own.
    #[get("class-filters")]
    fn class_filters(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// Has no enhancers at the level of the class.
#[injectable]
struct Plain {
    trace: Arc<Trace>,
}

#[controller("plain")]
impl Plain {
    /// Always fails.
    #[get]
    fn fail(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }

    /// Records the kind of the context.
    #[get("kind")]
    #[use_guards(Mark<'M', 1>)]
    #[use_interceptors(Mark<'M', 1>)]
    fn kind(&self, #[context] ctx: ExecutionContext) -> &'static str {
        self.trace.push(format!("handler {:?}", ctx.get_type()));
        "done"
    }
}

/// Two global components of every kind, each with an injected field.
#[module(
    controllers = [Flow, Plain],
    providers = [
        Trace,
        { provide: APP_GUARD, use_class: Mark<'A', 1> },
        { provide: APP_GUARD, use_class: Mark<'A', 2> },
        { provide: APP_INTERCEPTOR, use_class: Mark<'A', 1> },
        { provide: APP_INTERCEPTOR, use_class: Mark<'A', 2> },
        { provide: APP_PIPE, use_class: Mark<'A', 1> },
        { provide: APP_PIPE, use_class: Mark<'A', 2> },
        { provide: APP_FILTER, use_class: Mark<'A', 1> },
        { provide: APP_FILTER, use_class: Mark<'A', 2> },
    ],
    exports = [Trace],
)]
struct GlobalModule;

/// P1: field-injected guards run global, controller, method, in declaration order within a level.
#[tokio::test]
async fn p1_a_guard_order_fields() {
    let (_, events) = get::<GlobalModule>("/flow/ok/7").await;
    let expected = [
        "guard A1", "guard A2", "guard C1", "guard C2", "guard M1", "guard M2",
    ];
    assert_eq!(only(&events, &["guard"]), expected);
}

/// P4: field-injected interceptors wrap the handler; the "after" parts run in the reverse order of the "before" parts.
#[tokio::test]
async fn p4_a_interceptors_wrap_fields() {
    let (_, events) = get::<GlobalModule>("/flow/ok/7").await;
    let expected = [
        "before A1",
        "before A2",
        "before C1",
        "before C2",
        "before M1",
        "before M2",
        "handler",
        "after M2",
        "after M1",
        "after C2",
        "after C1",
        "after A2",
        "after A1",
    ];
    assert_eq!(only(&events, &["before", "handler", "after"]), expected);
}

/// P1: field-injected pipes run global, controller, method, then the parameter's own, in declaration order.
#[tokio::test]
async fn p1_c_pipe_order_fields() {
    let (answer, events) = get::<GlobalModule>("/flow/ok/7").await;
    let expected = [
        "pipe A1", "pipe A2", "pipe C1", "pipe C2", "pipe M1", "pipe M2", "pipe P1", "pipe P2",
    ];
    assert_eq!(only(&events, &["pipe"]), expected);
    assert_eq!(answer.plain(), (200, "7"));
}

/// P1: of two field-injected filters at one level, the last declared runs, and only that one.
#[tokio::test]
async fn p1_d_last_declared_filter_runs_fields() {
    let (answer, events) = get::<GlobalModule>("/flow/method-filters").await;
    assert_eq!(only(&events, &["filter"]), ["filter M2"]);
    assert_eq!(answer.text(), "filter M2");
}

/// P1 and P7: field-injected filters are tried method, controller, global; the nearest level that has one answers.
#[tokio::test]
async fn p1_e_filter_levels_fields() {
    let (_, events) = get::<GlobalModule>("/flow/class-filters").await;
    assert_eq!(only(&events, &["filter"]), ["filter C2"]);
    let (_, events) = get::<GlobalModule>("/plain").await;
    assert_eq!(only(&events, &["filter"]), ["filter A2"]);
}

/// P6: field-injected pipes run after the "before" part of every interceptor and right before the handler.
#[tokio::test]
async fn p6_a_pipes_after_interceptors_fields() {
    let (_, events) = get::<GlobalModule>("/flow/ok/7").await;
    let position = |event: &str| events.iter().position(|one| one == event).unwrap();
    assert!(position("guard M2") < position("before A1"));
    assert_eq!(position("before M2") + 1, position("pipe A1"));
    assert_eq!(position("pipe P2") + 1, position("handler"));
    assert_eq!(position("handler") + 1, position("after M2"));
    assert_eq!(events.len(), 6 + 6 + 8 + 1 + 6);
}

/// P7: a filter reply without a status takes the status of the exception, also from a field-injected filter.
#[tokio::test]
async fn p7_c_filter_without_status_fields() {
    let (answer, _) = get::<GlobalModule>("/flow/method-filters").await;
    assert_eq!(answer.status.as_u16(), 404);
}

/// P7: an unknown route passes through the global filters only, here a field-injected `APP_FILTER`; no guard runs.
#[tokio::test]
async fn p7_d_unknown_route_fields() {
    let (answer, events) = get::<GlobalModule>("/nowhere").await;
    assert_eq!(events, ["filter A2"]);
    assert_eq!(answer.plain(), (404, "filter A2"));
}

/// P9: every `APP_*` class receives the module's own instance of its dependency in its field.
#[tokio::test]
async fn p9_a_app_components_share_the_provider_fields() {
    let (_, events) = get::<GlobalModule>("/flow/ok/7").await;
    let global = only(&events, &["guard A", "before A", "pipe A", "after A"]);
    let expected = [
        "guard A1",
        "guard A2",
        "before A1",
        "before A2",
        "pipe A1",
        "pipe A2",
        "after A2",
        "after A1",
    ];
    assert_eq!(global, expected);
}

/// P10: the pipeline of a field-injected controller gives the same order for HTTP and RPC; the context tells them
/// apart.
#[tokio::test]
async fn p10_a_rpc_runs_the_same_pipeline_fields() {
    let mut app = launch::<GlobalModule>().await;
    let router = start(&mut app).await;
    let trace = app.get::<Trace>();
    let expected = |handler: &str| {
        let events = [
            "guard A1",
            "guard A2",
            "guard M1",
            "before A1",
            "before A2",
            "before M1",
            handler,
            "after M1",
            "after A2",
            "after A1",
        ];
        events.map(str::to_owned)
    };

    call("GET", "/plain/kind").send(&router).await;
    assert_eq!(trace.take(), expected("handler Http"));

    let routes = app.routes().unwrap();
    let route = routes.iter().find(|route| route.path() == "/plain/kind");
    let message = RpcMessage::new("plain.kind", json!({}));
    let answer = dispatch(route.unwrap(), ArgumentsHost::rpc(message)).await;
    assert_eq!(answer.plain(), (200, "done"));
    assert_eq!(trace.take(), expected("handler Rpc"));
}

/// Guard that rejects every request.
#[injectable]
struct Deny {
    trace: Arc<Trace>,
}

impl CanActivate for Deny {
    /// Records the call and rejects it.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        self.trace.push("deny");
        Ok(false)
    }
}

/// Guard that fails. A tuple struct.
#[injectable]
struct Refuse(Arc<Trace>);

impl CanActivate for Refuse {
    /// Records the call and fails with a conflict.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        self.0.push("refuse");
        Err(ConflictException::new("refused").into())
    }
}

/// Interceptor that answers by itself.
#[injectable]
struct Short {
    trace: Arc<Trace>,
}

impl Interceptor for Short {
    /// Records the call and answers without calling the handler.
    async fn intercept(&self, _: &ExecutionContext, _: CallHandler<'_>) -> Result<Reply> {
        self.trace.push("short");
        Ok(Reply::data("short"))
    }
}

/// Pipe that fails.
#[injectable]
struct Reject {
    trace: Arc<Trace>,
}

impl PipeTransform for Reject {
    type Output = Value;

    /// Records the call and fails with a bad request.
    async fn transform(&self, _: Value, _: &ArgumentMetadata) -> Result<Value> {
        self.trace.push("reject");
        Err(BadRequestException::new("rejected").into())
    }
}

/// Filter for conflicts only.
#[injectable]
struct OnConflict<const LEVEL: char> {
    trace: Arc<Trace>,
}

impl<const LEVEL: char> ExceptionFilter for OnConflict<LEVEL> {
    type Exception = ConflictException;

    /// Records the level and answers without a status.
    async fn catch(&self, _: &ConflictException, _: &ArgumentsHost) -> Result<Reply> {
        self.trace.push(format!("conflict {LEVEL}"));
        Ok(Reply::data("conflict"))
    }
}

/// Filter for missing things only. A tuple struct with a second field.
#[injectable]
struct OnNotFound<const LEVEL: char>(Arc<Trace>, Reflector);

impl<const LEVEL: char> ExceptionFilter for OnNotFound<LEVEL> {
    type Exception = NotFoundException;

    /// Records the level and answers without a status.
    async fn catch(&self, _: &NotFoundException, _: &ArgumentsHost) -> Result<Reply> {
        let Reflector = self.1;
        self.0.push(format!("not found {LEVEL}"));
        Ok(Reply::data("not found"))
    }
}

/// Filter that fails itself.
#[injectable]
struct BrokenFilter {
    trace: Arc<Trace>,
}

impl ExceptionFilter for BrokenFilter {
    type Exception = Exception;

    /// Records the call and fails with another exception, one that the filter of the controller would catch.
    async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
        self.trace.push("broken filter");
        Err(NotFoundException::new("from filter").into())
    }
}

/// The scenarios in which one enhancer stops or redirects the request.
#[injectable]
struct Edge {
    trace: Arc<Trace>,
}

#[controller("edge")]
#[use_filters(OnNotFound<'C'>)]
impl Edge {
    /// Rejected by the second of its guards.
    #[get("denied/:id")]
    #[use_guards(Mark<'M', 1>, Deny, Mark<'M', 2>)]
    #[use_interceptors(Mark<'M', 1>)]
    #[use_pipes(Mark<'M', 1>)]
    fn denied(&self, #[param("id")] _id: String) {
        self.trace.push("handler");
    }

    /// Its first guard fails.
    #[get("guard-error")]
    #[use_guards(Refuse, Mark<'M', 2>)]
    #[use_interceptors(Mark<'M', 1>)]
    #[use_filters(OnConflict<'M'>)]
    fn guard_error(&self) {
        self.trace.push("handler");
    }

    /// Never called: the second interceptor answers.
    #[get("short/:id")]
    #[use_interceptors(Mark<'M', 1>, Short, Mark<'M', 2>)]
    #[use_pipes(Mark<'M', 1>)]
    fn short(&self, #[param("id")] _id: String) {
        self.trace.push("handler");
    }

    /// Never called: the second pipe fails.
    #[get("pipe-error/:id")]
    #[use_interceptors(Mark<'M', 1>)]
    #[use_pipes(Mark<'M', 1>, Reject, Mark<'M', 2>)]
    #[use_filters(Mark<'M', 3>)]
    fn pipe_error(&self, #[param("id")] _id: String) {
        self.trace.push("handler");
    }

    /// Arguments to which the pipe of the route does not apply.
    #[get("unpiped")]
    #[use_pipes(Reject)]
    fn unpiped(&self, #[header("x-a")] a: String, #[context] _ctx: ExecutionContext) -> String {
        self.trace.push("handler");
        a
    }

    /// Fails with the error that the path names.
    #[get("typed/:kind")]
    #[use_filters(OnConflict<'M'>)]
    fn typed(&self, #[param("kind")] kind: String) -> Result<()> {
        Err(match kind.as_str() {
            "conflict" => ConflictException::new("taken").into(),
            "missing" => NotFoundException::new("no cat").into(),
            "gone" => GoneException::new("left").into(),
            _ => io::Error::other("secret").into(),
        })
    }

    /// Fails, and so does its filter.
    #[get("broken-filter")]
    #[use_filters(BrokenFilter)]
    fn broken_filter(&self) -> Result<()> {
        Err(ConflictException::new("taken").into())
    }
}

/// Serves [`Edge`] without global components.
#[module(controllers = [Edge], providers = [Trace], exports = [Trace])]
struct EdgeModule;

/// P2: a field-injected guard returning `false` gives a 403; later guards, interceptors, pipes and the handler do not
/// run.
#[tokio::test]
async fn p2_a_denied_request_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/denied/1").await;
    let body = json!({ "message": "Forbidden resource", "error": "Forbidden", "statusCode": 403 });
    assert_eq!(answer.json(), (403, body));
    assert_eq!(events, ["guard M1", "deny"]);
}

/// P3: the error of a field-injected guard goes to the filters; later guards and the interceptors do not run.
#[tokio::test]
async fn p3_a_guard_error_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/guard-error").await;
    assert_eq!(answer.plain(), (409, "conflict"));
    assert_eq!(events, ["refuse", "conflict M"]);
}

/// P5: a field-injected interceptor that does not call `next.handle()` answers alone; the pipes and the handler do
/// not run.
#[tokio::test]
async fn p5_a_interceptor_replies_alone_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/short/1").await;
    assert_eq!(answer.plain(), (200, "short"));
    assert_eq!(events, ["before M1", "short", "after M1"]);
}

/// P6: when a field-injected pipe fails, later pipes and the handler do not run; the error passes back through the
/// interceptors, then reaches the filter.
#[tokio::test]
async fn p6_c_pipe_error_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/pipe-error/1").await;
    assert_eq!(answer.plain(), (400, "filter M3"));
    let expected = ["before M1", "pipe M1", "reject", "after M1", "filter M3"];
    assert_eq!(events, expected);
}

/// P6: a field-injected pipe of the route does not apply to `header(..)` or `context()` arguments.
#[tokio::test]
async fn p6_f_arguments_without_route_pipes_fields() {
    let mut app = launch::<EdgeModule>().await;
    let router = start(&mut app).await;
    let request = call("GET", "/edge/unpiped").header("x-a", "h");
    assert_eq!(request.send(&router).await.plain(), (200, "h"));
    assert_eq!(app.get::<Trace>().take(), ["handler"]);
}

/// P7: the nearest field-injected filter that matches the type runs, and exactly one: a nearer one on another type is
/// skipped.
#[tokio::test]
async fn p7_a_nearest_matching_filter_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/typed/conflict").await;
    assert_eq!(answer.plain(), (409, "conflict"));
    assert_eq!(events, ["conflict M"]);
    let (answer, events) = get::<EdgeModule>("/edge/typed/missing").await;
    assert_eq!(answer.plain(), (404, "not found"));
    assert_eq!(events, ["not found C"]);
}

/// P7: the own error of a field-injected filter goes to the default filter, not to the filter of the controller.
#[tokio::test]
async fn p7_b_failing_filter_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/broken-filter").await;
    let body = json!({ "message": "from filter", "error": "Not Found", "statusCode": 404 });
    assert_eq!(answer.json(), (404, body));
    assert_eq!(events, ["broken filter"]);
}

/// P8: when no field-injected filter matches, an HTTP exception becomes its own response.
#[tokio::test]
async fn p8_a_default_filter_http_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/typed/gone").await;
    let body = json!({ "message": "left", "error": "Gone", "statusCode": 410 });
    assert_eq!(answer.json(), (410, body));
    assert_eq!(events, NOTHING);
}

/// P8: when no field-injected filter matches, any other error becomes an opaque 500.
#[tokio::test]
async fn p8_b_default_filter_other_errors_fields() {
    let (answer, events) = get::<EdgeModule>("/edge/typed/other").await;
    let body = json!({ "statusCode": 500, "message": "Internal server error" });
    assert_eq!(answer.json(), (500, body));
    assert_eq!(events, NOTHING);
}

/// Hooks that run during `init`, in phase order.
const INIT: [&str; 2] = ["on_module_init", "on_application_bootstrap"];

/// Hooks that run during `close`, in phase order.
const SHUTDOWN: [&str; 3] = [
    "on_module_destroy",
    "before_application_shutdown",
    "on_application_shutdown",
];

/// Lists the events of phases that each run for all `names`, in order.
fn phases(names: &[&str], hooks: &[&str]) -> Vec<String> {
    let of_hook = |hook| names.iter().map(move |name| format!("{name} {hook}"));
    hooks.iter().flat_map(of_hook).collect()
}

/// Provider without dependencies, at the bottom of the graph.
#[injectable]
struct Store;

/// Owns the store.
#[module(providers = [Store], exports = [Store])]
struct StoreModule;

/// Provider whose dependency comes from an import.
#[injectable]
struct Catalog {
    #[allow(dead_code)]
    store: Arc<Store>,
}

/// Owns the catalog.
#[module(imports = [StoreModule], providers = [Catalog], exports = [Catalog])]
struct CatalogModule;

/// Provider of the root, with a dependency from each import.
#[injectable]
struct Pricing {
    #[allow(dead_code)]
    catalog: Arc<Catalog>,
    #[allow(dead_code)]
    store: Arc<Store>,
}

/// Provider of the root that needs another one. A tuple struct.
#[injectable]
struct Audit(#[allow(dead_code)] Arc<Pricing>);

/// Global guard whose dependency comes from an import.
#[injectable]
struct ShopGate(#[allow(dead_code)] Arc<Catalog>);

/// Guard of the controller.
#[injectable]
struct ShopGuard {
    #[allow(dead_code)]
    pricing: Arc<Pricing>,
}

/// Implements `CanActivate` by allowing every request.
macro_rules! allow_all {
    ($($guard:ty),+) => {
        $(impl CanActivate for $guard {
            /// Allows every request.
            async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
                Ok(true)
            }
        })+
    };
}

allow_all!(ShopGate, ShopGuard);

/// Interceptor of the controller.
#[injectable]
struct ShopInterceptor(#[allow(dead_code)] Arc<Store>);

impl Interceptor for ShopInterceptor {
    /// Calls the handler. Fails when it fails.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        next.handle().await
    }
}

/// Filter of the controller.
#[injectable]
struct ShopFilter {
    #[allow(dead_code)]
    audit: Arc<Audit>,
}

impl ExceptionFilter for ShopFilter {
    type Exception = Exception;

    /// Answers with a value.
    async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
        Ok(Reply::data("caught"))
    }
}

/// Pipe of one parameter.
#[injectable]
struct ShopPipe {
    #[allow(dead_code)]
    catalog: Arc<Catalog>,
}

impl PipeTransform for ShopPipe {
    type Output = Value;

    /// Returns the value unchanged.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        Ok(value)
    }
}

/// Controller of the root: one dependency is imported, the other is the root's own.
#[injectable]
struct Shop {
    #[allow(dead_code)]
    catalog: Arc<Catalog>,
    #[allow(dead_code)]
    audit: Arc<Audit>,
}

#[controller("shop")]
#[use_guards(ShopGuard)]
#[use_interceptors(ShopInterceptor)]
#[use_filters(ShopFilter)]
impl Shop {
    /// Returns the argument.
    #[get(":id")]
    fn find(&self, #[param("id", ShopPipe)] id: Value) -> Value {
        id
    }
}

/// Root: lists a provider before the one it needs, and imports the modules nearest first.
#[module(
    imports = [CatalogModule, StoreModule],
    controllers = [Shop],
    providers = [Audit, Pricing, { provide: APP_GUARD, use_class: ShopGate }],
)]
struct ShopModule;

journal_hooks!(
    Store => "Store",
    StoreModule => "StoreModule",
    Catalog => "Catalog",
    CatalogModule => "CatalogModule",
    Pricing => "Pricing",
    Audit => "Audit",
    ShopGate => "ShopGate",
    ShopGuard => "ShopGuard",
    ShopInterceptor => "ShopInterceptor",
    ShopFilter => "ShopFilter",
    ShopPipe => "ShopPipe",
    Shop => "Shop",
    ShopModule => "ShopModule",
);

/// The classes of [`ShopModule`] and its imports in the order of rule L1.
const SHOP_ORDER: [&str; 13] = [
    "Store",
    "StoreModule",
    "Catalog",
    "CatalogModule",
    "Pricing",
    "Audit",
    "ShopGate",
    "Shop",
    "ShopGuard",
    "ShopInterceptor",
    "ShopFilter",
    "ShopPipe",
    "ShopModule",
];

/// The classes of [`ShopModule`] on shutdown (L2, L2.1): modules in the reverse of the init order, the providers of
/// each module in reverse registration order, and the module itself last.
const SHOP_SHUTDOWN_ORDER: [&str; 13] = [
    "ShopPipe",
    "ShopFilter",
    "ShopInterceptor",
    "ShopGuard",
    "Shop",
    "ShopGate",
    "Audit",
    "Pricing",
    "ShopModule",
    "Catalog",
    "CatalogModule",
    "Store",
    "StoreModule",
];

/// L1: field-injected classes initialize in dependency order: the imported modules first, by longest import path;
/// inside a module the providers, dependencies first, then `APP_*` classes, controllers, enhancers and the module.
/// Every `on_module_init` completes before any `on_application_bootstrap`.
#[tokio::test]
async fn l1_a_init_order_fields() {
    let mut app = launch::<ShopModule>().await;
    assert_eq!(take_journal(), NOTHING);
    app.init().await.unwrap();
    assert_eq!(take_journal(), phases(&SHOP_ORDER, &INIT));
}

/// L2: on shutdown the three phases run one after the other, each module in the reverse of the init order (L2.1: its providers reversed, the module last), for field-injected
/// classes of every kind.
#[tokio::test]
async fn l2_a_shutdown_order_fields() {
    let mut app = launch::<ShopModule>().await;
    app.init().await.unwrap();
    start_journal();
    app.close().await.unwrap();
    assert_eq!(take_journal(), phases(&SHOP_SHUTDOWN_ORDER, &SHUTDOWN));
    app.close().await.unwrap();
    assert_eq!(take_journal(), NOTHING);
}

/// L1: the field-injected controller of a module is served with the dependency that the module imports.
#[tokio::test]
async fn l1_c_controller_with_imported_dependency_is_served() {
    let router = serve::<ShopModule>().await;
    assert_eq!(
        call("GET", "/shop/4").send(&router).await.plain(),
        (200, "4")
    );
}

/// Resource that requests use, with hooks.
#[injectable]
struct Resource;

journal_hooks!(Resource => "Resource");

/// Interceptor around every route of [`Slow`].
#[injectable]
struct Around {
    #[allow(dead_code)]
    resource: Arc<Resource>,
}

impl Interceptor for Around {
    /// Records both sides of the handler. Fails when it fails.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        record("before");
        let reply = next.handle().await;
        record("after");
        reply
    }
}

/// Controller with a route that waits at the injected gate.
#[injectable]
struct Slow {
    gate: Arc<Gate>,
    #[allow(dead_code)]
    resource: Arc<Resource>,
}

#[controller]
#[use_interceptors(Around)]
impl Slow {
    /// Records its start, waits at the gate and records its end.
    #[get("slow")]
    async fn slow(&self) -> &'static str {
        record("handler start");
        self.gate.pass().await;
        record("handler end");
        "done"
    }

    /// Answers at once.
    #[get("ping")]
    fn ping(&self) -> &'static str {
        "pong"
    }
}

/// Serves [`Slow`] and exports its gate to the test.
#[module(
    controllers = [Slow],
    providers = [Resource, { provide: Gate, use_value: Gate::default() }],
    exports = [Gate],
)]
struct SlowModule;

/// Application serving in a task.
struct Server {
    address: SocketAddr,
    handle: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

/// L3: graceful shutdown waits for the running request of a field-injected controller; the drain happens between
/// `before_application_shutdown` and `on_application_shutdown`.
#[tokio::test]
async fn l3_a_waits_for_running_request_fields() {
    let app = launch::<SlowModule>().await;
    let gate = app.get::<Gate>();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = Server {
        address: listener.local_addr().unwrap(),
        handle: app.shutdown_handle(),
        task: tokio::spawn(app.listen(listener)),
    };
    let (status, _) = within("first answer", get_over_tcp(server.address, "/ping")).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    let request = tokio::spawn(get_over_tcp(server.address, "/slow"));
    gate.reached(1).await;
    start_journal();

    server.handle.shutdown();
    let refused = async { while TcpStream::connect(server.address).await.is_ok() {} };
    within("connections are refused", refused).await;
    let before = [
        "Resource on_module_destroy",
        "Resource before_application_shutdown",
    ];
    assert_eq!(take_journal(), before);
    gate.open(1);
    let (status, _) = within("answer", request).await.unwrap();
    assert_eq!(status, "HTTP/1.1 200 OK");
    within("listen returns", server.task)
        .await
        .unwrap()
        .unwrap();
    let after = ["handler end", "after", "Resource on_application_shutdown"];
    assert_eq!(take_journal(), after);
}

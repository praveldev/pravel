//! The 0.1 scenarios of rules P1 to P9 with macro modules and controllers.
//!
//! The expected orders are those of `pipeline.rs`, where the NestJS sources are listed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use pravel::{Identity, prelude::*};
use pravel_parity::*;
use serde_json::json;

/// Returns the events of the given kinds, in order.
fn only(events: &[String], kinds: &[&str]) -> Vec<String> {
    let wanted = |event: &&String| kinds.iter().any(|kind| event.starts_with(kind));
    events.iter().filter(wanted).cloned().collect()
}

/// Uses two enhancers of every kind at both of its levels.
#[injectable]
struct LevelsController;

#[controller("levels")]
#[use_filters(Step<'C', 1>, Step<'C', 2>)]
#[use_pipes(Step<'C', 1>, Step<'C', 2>)]
#[use_interceptors(Step<'C', 1>, Step<'C', 2>)]
#[use_guards(Step<'C', 1>, Step<'C', 2>)]
impl LevelsController {
    /// Records the call.
    #[get("ok/:id")]
    #[use_pipes(Step<'M', 1>, Step<'M', 2>)]
    #[use_guards(Step<'M', 1>, Step<'M', 2>)]
    #[use_interceptors(Step<'M', 1>, Step<'M', 2>)]
    fn ok(&self, #[param("id", Step<'P', 1>, Step<'P', 2>)] id: Value) -> Value {
        record("handler");
        id
    }

    /// Fails, with two filters of its own.
    #[get("method-filters")]
    #[use_filters(Step<'M', 1>, Step<'M', 2>)]
    fn method_filters(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }

    /// Fails without a filter of its own.
    #[get("class-filters")]
    fn class_filters(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// Fails without any filter.
#[injectable]
struct BareController;

#[controller("bare")]
impl BareController {
    /// Always fails.
    #[get]
    fn fail(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// Serves the two controllers.
#[module(controllers = [LevelsController, BareController])]
struct LevelsModule;

/// Sends a GET request to [`LevelsModule`], which has two global enhancers of every kind. Returns the events.
async fn levels(path: &str) -> Vec<String> {
    let mut app = launch::<LevelsModule>().await;
    app.use_global_guards(Step::<'G', 1>)
        .use_global_guards(Step::<'G', 2>)
        .use_global_interceptors(Step::<'G', 1>)
        .use_global_interceptors(Step::<'G', 2>)
        .use_global_pipes(Step::<'G', 1>)
        .use_global_pipes(Step::<'G', 2>)
        .use_global_filters(Step::<'G', 1>)
        .use_global_filters(Step::<'G', 2>);
    call("GET", path).send(&start(&mut app).await).await;
    take_journal()
}

/// P1: guards run global, controller, method, in the order of the attribute.
#[tokio::test]
async fn p1_a_guard_order_macro() {
    let events = levels("/levels/ok/1").await;
    let names = ["G1", "G2", "C1", "C2", "M1", "M2"];
    let expected = names.map(|name| format!("guard {name}"));
    assert_eq!(only(&events, &["guard"]), expected);
}

/// P1 and P4: interceptors enter global, controller, method and leave in the exact reverse order.
#[tokio::test]
async fn p1_b_interceptor_order_macro() {
    let events = levels("/levels/ok/1").await;
    let names = ["G1", "G2", "C1", "C2", "M1", "M2"];
    let before = names.iter().map(|name| format!("before {name}"));
    let after = names.iter().rev().map(|name| format!("after {name}"));
    let expected: Vec<_> = before.chain(["handler".to_owned()]).chain(after).collect();
    assert_eq!(only(&events, &["before", "handler", "after"]), expected);
}

/// P1: pipes run global, controller, method, then those of the parameter, in the order of the attribute.
#[tokio::test]
async fn p1_c_pipe_order_macro() {
    let events = levels("/levels/ok/1").await;
    let names = ["G1", "G2", "C1", "C2", "M1", "M2", "P1", "P2"];
    let expected = names.map(|name| format!("pipe {name} Param(id)"));
    assert_eq!(only(&events, &["pipe"]), expected);
}

/// P1: among the filters of one attribute, the last one is tried first, and only one runs.
#[tokio::test]
async fn p1_d_last_declared_filter_runs_macro() {
    let events = levels("/levels/method-filters").await;
    assert_eq!(only(&events, &["filter"]), ["filter M2"]);
}

/// P1 and P7: the nearest level wins: method, then controller, then global.
#[tokio::test]
async fn p1_e_filter_levels_macro() {
    for (path, expected) in [
        ("/levels/method-filters", "filter M2"),
        ("/levels/class-filters", "filter C2"),
        ("/bare", "filter G2"),
    ] {
        let events = levels(path).await;
        assert_eq!(only(&events, &["filter"]), [expected], "{path}");
    }
}

/// Imported by [`GlobalModule`], with one global component of every kind.
#[module(providers = [
    { provide: APP_FILTER, use_class: Step<'I', 1> },
    { provide: APP_PIPE, use_class: Step<'I', 1> },
    { provide: APP_INTERCEPTOR, use_class: Step<'I', 1> },
    { provide: APP_GUARD, use_class: Step<'I', 1> },
])]
struct ImportedModule;

/// Serves the routes of the global components.
#[injectable]
struct GlobalController;

#[controller("x")]
impl GlobalController {
    /// Records the call.
    #[get("ok/:id")]
    fn ok(&self, #[param("id")] _id: String) {
        record("handler");
    }

    /// Always fails.
    #[get("fail")]
    fn fail(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// Root module with one global component of every kind.
#[module(
    imports = [ImportedModule],
    controllers = [GlobalController],
    providers = [
        { provide: APP_GUARD, use_class: Step<'R', 1> },
        { provide: APP_INTERCEPTOR, use_class: Step<'R', 1> },
        { provide: APP_PIPE, use_class: Step<'R', 1> },
        { provide: APP_FILTER, use_class: Step<'R', 1> },
    ],
)]
struct GlobalModule;

/// Sends a GET request to [`GlobalModule`], with one `use_global_*` component of every kind. Returns the events.
async fn globals(path: &str) -> Vec<String> {
    let mut app = launch::<GlobalModule>().await;
    app.use_global_guards(Step::<'G', 1>)
        .use_global_interceptors(Step::<'G', 1>)
        .use_global_pipes(Step::<'G', 1>)
        .use_global_filters(Step::<'G', 1>);
    call("GET", path).send(&start(&mut app).await).await;
    take_journal()
}

/// P1.1: `APP_GUARD` entries follow the modules in pre-order from the root, then come `use_global_guards`.
#[tokio::test]
async fn p1_f_app_guards_before_global_guards_macro() {
    let events = globals("/x/ok/1").await;
    let expected = ["guard R1", "guard I1", "guard G1"];
    assert_eq!(only(&events, &["guard"]), expected);
}

/// P1.1: filters reverse the global list: `use_global_filters`, then the last `APP_FILTER`.
#[tokio::test]
async fn p1_g_global_filter_before_app_filter_macro() {
    let events = globals("/x/fail").await;
    assert_eq!(only(&events, &["filter"]), ["filter G1"]);
    let router = serve::<GlobalModule>().await;
    let answer = call("GET", "/x/fail").send(&router).await;
    assert_eq!(answer.plain(), (404, "filter I1"));
}

/// P1.1: `APP_INTERCEPTOR` entries wrap those of `use_global_interceptors`.
#[tokio::test]
async fn p1_h_app_interceptors_before_global_interceptors_macro() {
    let events = globals("/x/ok/1").await;
    let expected = [
        "before R1",
        "before I1",
        "before G1",
        "handler",
        "after G1",
        "after I1",
        "after R1",
    ];
    assert_eq!(only(&events, &["before", "handler", "after"]), expected);
}

/// P1.1: `APP_PIPE` entries run before those of `use_global_pipes`.
#[tokio::test]
async fn p1_i_app_pipes_before_global_pipes_macro() {
    let events = globals("/x/ok/1").await;
    let expected = ["R1", "I1", "G1"].map(|name| format!("pipe {name} Param(id)"));
    assert_eq!(only(&events, &["pipe"]), expected);
}

/// The scenarios with one special enhancer.
#[injectable]
struct SingleController;

/// Guard that rejects every request.
#[injectable]
struct Deny;

impl CanActivate for Deny {
    /// Records the call and rejects it.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record("deny");
        Ok(false)
    }
}

/// Interceptor that wraps the data.
#[injectable]
struct Wrap;

impl Interceptor for Wrap {
    /// Wraps the data in an object. Fails when the handler fails.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let reply = next.handle().await?;
        reply.map_data(|data| json!({ "data": data }))
    }
}

/// Interceptor that answers by itself.
#[injectable]
struct Cached;

impl Interceptor for Cached {
    /// Answers without calling the handler.
    async fn intercept(&self, _: &ExecutionContext, _: CallHandler<'_>) -> Result<Reply> {
        Ok(Reply::data("cached"))
    }
}

/// Pipe that adds 1 to a number and records its name and the kind of the argument.
#[injectable]
struct Increment<const NAME: char>;

impl<const NAME: char> PipeTransform for Increment<NAME> {
    type Output = Value;

    /// Returns the next number. Fails when the value is not an integer.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
        record(format!("{NAME} {:?}", metadata.kind));
        let number = value.as_i64().ok_or_else(BadRequestException::default)?;
        Ok(json!(number + 1))
    }
}

#[controller("x")]
impl SingleController {
    /// Rejected by the first of its guards.
    #[get("denied/:id")]
    #[use_guards(Deny, Step<'M', 2>)]
    #[use_interceptors(Step<'M', 1>)]
    #[use_pipes(Step<'M', 1>)]
    fn denied(&self, #[param("id")] _id: String) {
        record("handler");
    }

    /// Answers with data that is wrapped.
    #[post("wrapped")]
    #[use_interceptors(Wrap)]
    fn wrapped(&self) -> &'static str {
        "ok"
    }

    /// Never called.
    #[get("cached/:id")]
    #[use_interceptors(Cached)]
    #[use_pipes(Step<'M', 1>)]
    fn cached(&self, #[param("id")] _id: String) {
        record("handler");
    }

    /// Two arguments with own pipes.
    #[get("two/:a/:b")]
    #[use_pipes(Step<'M', 1>)]
    fn two(&self, #[param("a", Step<'X', 1>)] _a: Value, #[param("b", Step<'Y', 1>)] _b: Value) {}

    /// Arguments to which the pipes of the route do not apply.
    #[get("skipped")]
    #[use_pipes(Step<'M', 1>)]
    fn skipped(
        &self,
        #[header("x-a", Identity)] header: Value,
        #[context] _ctx: ExecutionContext,
        #[custom(custom_typed(|_| Ok(1_u8)))] typed: u8,
    ) -> Value {
        json!([header, typed])
    }

    /// Argument read by a custom source with a pipe of its own.
    #[get("custom")]
    #[use_pipes(Increment<'M'>)]
    fn custom(&self, #[custom(custom(|_| Ok(1)).pipe(Increment::<'X'>))] value: Value) -> Value {
        value
    }

    /// Header with a pipe of its own.
    #[get("header")]
    #[use_pipes(Step<'M', 1>)]
    fn header(&self, #[header("x-a", ParseIntPipe)] value: i64) -> [i64; 1] {
        [value]
    }
}

/// Serves [`SingleController`].
#[module(controllers = [SingleController])]
struct SingleModule;

/// P2: a guard returning `false` gives 403 with the body of NestJS.
#[tokio::test]
async fn p2_a_denied_request_is_403_macro() {
    let router = serve::<SingleModule>().await;
    let answer = call("GET", "/x/denied/1").send(&router).await;
    let body = json!({ "message": "Forbidden resource", "error": "Forbidden", "statusCode": 403 });
    assert_eq!(answer.json(), (403, body));
}

/// P2: after a guard returned `false`, later guards, interceptors, pipes and the handler do not run.
#[tokio::test]
async fn p2_b_denied_request_stops_macro() {
    let router = serve::<SingleModule>().await;
    call("GET", "/x/denied/1").send(&router).await;
    assert_eq!(take_journal(), ["deny"]);
}

/// P4: an interceptor can map the handler's data; the status is kept.
#[tokio::test]
async fn p4_a_interceptor_maps_data_macro() {
    let router = serve::<SingleModule>().await;
    let answer = call("POST", "/x/wrapped").send(&router).await;
    assert_eq!(answer.json(), (201, json!({ "data": "ok" })));
}

/// P5: an interceptor that does not call `handle()` provides the reply; pipes and handler do not run.
#[tokio::test]
async fn p5_a_interceptor_replies_alone_macro() {
    let router = serve::<SingleModule>().await;
    let answer = call("GET", "/x/cached/1").send(&router).await;
    assert_eq!(answer.plain(), (200, "cached"));
    assert!(take_journal().is_empty());
}

/// P6: for each argument, route-level pipes run before the argument's own pipes.
#[tokio::test]
async fn p6_d_pipes_per_argument_macro() {
    let router = serve::<SingleModule>().await;
    call("GET", "/x/two/1/2").send(&router).await;
    let expected = [
        "pipe M1 Param(a)",
        "pipe X1 Param(a)",
        "pipe M1 Param(b)",
        "pipe Y1 Param(b)",
    ];
    assert_eq!(take_journal(), expected);
}

/// P6.2: route-level pipes do not apply to headers, the context or `custom_typed` arguments.
#[tokio::test]
async fn p6_f_arguments_without_route_pipes_macro() {
    let router = serve::<SingleModule>().await;
    let answer = call("GET", "/x/skipped").header("x-a", "h");
    assert_eq!(answer.send(&router).await.json(), (200, json!(["h", 1])));
    assert!(take_journal().is_empty());
}

/// P6.2: global, controller, method and own pipes all apply to a `custom` argument.
#[tokio::test]
async fn p6_g_custom_argument_with_route_pipes_macro() {
    /// Applies a pipe to the whole controller.
    #[injectable]
    struct CustomController;

    #[controller("custom")]
    #[use_pipes(Increment<'C'>)]
    impl CustomController {
        /// Returns the converted value.
        #[get]
        #[use_pipes(Increment<'M'>)]
        fn read(&self, #[custom(custom(|_| Ok(1)).pipe(Increment::<'X'>))] value: Value) -> Value {
            value
        }
    }

    /// Serves the controller.
    #[module(controllers = [CustomController])]
    struct CustomModule;

    let mut app = launch::<CustomModule>().await;
    app.use_global_pipes(Increment::<'G'>);
    let answer = call("GET", "/custom").send(&start(&mut app).await).await;
    assert_eq!(answer.plain(), (200, "5"));
    let expected = ["G Custom", "C Custom", "M Custom", "X Custom"];
    assert_eq!(take_journal(), expected);
}

/// P6.2: a header argument runs its own pipe and still skips route-level pipes.
#[tokio::test]
async fn p6_h_header_with_own_pipe_macro() {
    let router = serve::<SingleModule>().await;
    let valid = call("GET", "/x/header").header("x-a", "7");
    assert_eq!(valid.send(&router).await.json(), (200, json!([7])));
    let invalid = call("GET", "/x/header").header("x-a", "x");
    assert_eq!(invalid.send(&router).await.status, 400);
    assert!(take_journal().is_empty());
}

/// Service counting the requests.
#[derive(Default)]
struct Counter(AtomicUsize);

#[injectable]
impl Counter {
    /// Creates a counter at zero.
    fn new() -> Self {
        Self::default()
    }
}

/// Global guard with a dependency.
struct CountingGuard(Arc<Counter>);

#[injectable]
impl CountingGuard {
    /// Creates the guard.
    fn new(counter: Arc<Counter>) -> Self {
        Self(counter)
    }
}

impl CanActivate for CountingGuard {
    /// Counts the request and allows it.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// Module with a guard for the whole application.
#[module(
    controllers = [SingleController],
    providers = [{ provide: APP_GUARD, use_class: CountingGuard }, Counter],
    exports = [Counter],
)]
struct CountingModule;

/// P9: an `APP_GUARD` receives the module's shared instance of a service.
#[tokio::test]
async fn p9_a_app_guard_with_dependency_macro() {
    let mut app = launch::<CountingModule>().await;
    let router = start(&mut app).await;
    call("POST", "/x/wrapped").send(&router).await;
    call("POST", "/x/wrapped").send(&router).await;
    assert_eq!(app.get::<Counter>().0.load(Ordering::SeqCst), 2);
}

/// The macro controller of [`LevelsController::ok`] and its hand-written form.
mod twin {
    use super::*;

    /// The route of [`LevelsController::ok`] by hand.
    pub struct ByHand;

    impl Controller for ByHand {
        type Injectables = ();

        /// Declares the enhancers in the order kind by kind, unlike the attributes of the macro form.
        fn routes((): ()) -> ControllerBuilder<Self> {
            let route = RouteBuilder::get("ok/:id")
                .use_guards(Step::<'M', 1>)
                .use_guards(Step::<'M', 2>)
                .use_interceptors(Step::<'M', 1>)
                .use_interceptors(Step::<'M', 2>)
                .use_pipes(Step::<'M', 1>)
                .use_pipes(Step::<'M', 2>)
                .params((param("id").pipe(Step::<'P', 1>).pipe(Step::<'P', 2>),))
                .handler(|_: Arc<Self>, id: Value| async move {
                    record("handler");
                    Ok::<_, Exception>(id)
                });
            ControllerBuilder::new("levels")
                .use_guards(Step::<'C', 1>)
                .use_guards(Step::<'C', 2>)
                .use_interceptors(Step::<'C', 1>)
                .use_interceptors(Step::<'C', 2>)
                .use_pipes(Step::<'C', 1>)
                .use_pipes(Step::<'C', 2>)
                .use_filters(Step::<'C', 1>)
                .use_filters(Step::<'C', 2>)
                .route(route)
        }
    }

    #[injectable]
    impl ByHand {
        /// Creates the controller.
        fn new() -> Self {
            Self
        }
    }

    /// Serves the hand-written controller.
    #[module(controllers = [ByHand])]
    pub struct ByHandModule;
}

/// K8-b: with every kind of enhancer at every level at once, the macro form and the hand-written form give the same
/// events, whatever the order of the `use_*` attributes on an item.
#[tokio::test]
async fn k8_b_all_kinds_at_all_levels() {
    /// Sends one request and returns the events and the body.
    async fn events<M: Module>() -> (Vec<String>, String) {
        let mut app = launch::<M>().await;
        app.use_global_guards(Step::<'G', 1>)
            .use_global_interceptors(Step::<'G', 1>)
            .use_global_pipes(Step::<'G', 1>);
        let answer = call("GET", "/levels/ok/7")
            .send(&start(&mut app).await)
            .await;
        (take_journal(), answer.text().to_owned())
    }
    let expected = [
        "guard G1",
        "guard C1",
        "guard C2",
        "guard M1",
        "guard M2",
        "before G1",
        "before C1",
        "before C2",
        "before M1",
        "before M2",
        "pipe G1 Param(id)",
        "pipe C1 Param(id)",
        "pipe C2 Param(id)",
        "pipe M1 Param(id)",
        "pipe M2 Param(id)",
        "pipe P1 Param(id)",
        "pipe P2 Param(id)",
        "handler",
        "after M2",
        "after M1",
        "after C2",
        "after C1",
        "after G1",
    ];
    let with_macros = events::<LevelsModule>().await;
    let by_hand = events::<twin::ByHandModule>().await;
    assert_eq!(with_macros.0, expected);
    assert_eq!(with_macros, by_hand);
}

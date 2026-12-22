//! `#[controller]`: message and event handlers, run through the `MessageRouter` without a socket.

#![deny(warnings)]
// Clippy allows `unwrap` in test functions only, not in the classes and helpers they use.
#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use pravel::{
    BoxFuture, Decorators, DeserializePipe as ToDto, Identity, MessageRouter, RunningServer,
    Transport, prelude::*,
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;

/// Transport that hands its router to the test instead of opening a port.
struct Memory(oneshot::Sender<MessageRouter>);

impl Transport for Memory {
    /// Passes the router on, then waits for the shutdown. Never fails.
    async fn listen(
        self,
        router: MessageRouter,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<RunningServer> {
        let _ = self.0.send(router);
        Ok(Box::pin(async {
            shutdown.await;
            Ok(())
        }))
    }
}

/// What the test transport tells about a message.
#[derive(Clone)]
struct Origin(&'static str);

/// Starts a microservice and returns its router. The end of the test stops it.
async fn serve<M: Module>() -> MessageRouter {
    let (sender, receiver) = oneshot::channel();
    let app = Factory::create_microservice::<M>(Memory(sender)).await;
    tokio::spawn(app.unwrap().listen());
    receiver.await.unwrap()
}

/// Sends a request and returns the answer, or the error for the caller.
async fn ask(router: &MessageRouter, pattern: Value, data: Value) -> Result<Value, Value> {
    router.request(&pattern, data, Origin("test")).await
}

/// Controller for receivers and return types.
#[injectable]
struct ShapesController;

#[controller]
impl ShapesController {
    /// `&self`, sync, plain value.
    #[message_pattern("sync_plain")]
    fn sync_plain(&self) -> u8 {
        1
    }

    /// `&self`, async, `Result`.
    #[message_pattern("async_result")]
    async fn async_result(&self) -> Result<u8> {
        Ok(2)
    }

    /// `Arc<Self>`, sync, `Reply`.
    #[message_pattern("arc_sync")]
    fn arc_sync(self: Arc<Self>) -> Reply {
        Reply::data(3)
    }

    /// `Arc<Self>`, async, `Result<Reply>`.
    #[message_pattern("arc_async")]
    async fn arc_async(self: Arc<Self>) -> Result<Reply> {
        Ok(Reply::data(4))
    }

    /// Fails with an error for the caller.
    #[message_pattern("fails")]
    async fn fails(&self) -> Result<u8> {
        Err(RpcException::new("refused").into())
    }

    /// Returns nothing.
    #[message_pattern("unit")]
    fn unit(&self) {}

    /// Never compiled, and not declared.
    #[cfg(any())]
    #[message_pattern("missing")]
    fn missing(&self, #[payload] _data: Missing) -> Missing {}

    /// An HTTP route in the same controller.
    #[get("health")]
    fn health(&self) -> u8 {
        5
    }
}

/// Module of [`ShapesController`].
#[module(controllers = [ShapesController])]
struct ShapesModule;

/// MK1-a: receivers and return types are those of a route.
#[tokio::test]
async fn mk1_a_receivers_and_return_types() {
    let router = serve::<ShapesModule>().await;
    for (pattern, expected) in [
        ("sync_plain", json!(1)),
        ("async_result", json!(2)),
        ("arc_sync", json!(3)),
        ("arc_async", json!(4)),
        ("unit", Value::Null),
    ] {
        let answer = ask(&router, json!(pattern), Value::Null).await;
        assert_eq!(answer, Ok(expected), "{pattern}");
    }
    let error = ask(&router, json!("fails"), Value::Null).await.unwrap_err();
    assert!(error.to_string().contains("refused"), "{error}");
}

/// MK1-b: a handler left out by `#[cfg]` is not declared, and an HTTP route handles no message.
#[tokio::test]
async fn mk1_b_cfg() {
    let router = serve::<ShapesModule>().await;
    let mut routes: Vec<_> = router
        .patterns()
        .map(|(pattern, _)| pattern.route())
        .collect();
    routes.sort_unstable();
    let expected = [
        "arc_async",
        "arc_sync",
        "async_result",
        "fails",
        "sync_plain",
        "unit",
    ];
    assert_eq!(routes, expected);
}

/// Metadata of a handler.
static ROLE: MetadataKey<&str> = MetadataKey::new("role");

/// Records what the enhancers and handlers saw.
struct Journal(Mutex<Vec<String>>);

#[injectable]
impl Journal {
    /// Creates an empty journal.
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Adds an entry.
    fn add(&self, entry: impl Into<String>) {
        self.0.lock().unwrap().push(entry.into());
    }
}

/// Guard with a dependency and a hook.
#[injectable]
struct RoleGuard {
    journal: Arc<Journal>,
    reflector: Reflector,
}

impl CanActivate for RoleGuard {
    /// Records the metadata of the handler and allows the call.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let role = self.reflector.get(&ROLE, ctx.get_handler());
        self.journal
            .add(format!("guard {role:?} {}", ctx.get_handler().name()));
        Ok(true)
    }
}

impl OnModuleInit for RoleGuard {
    /// Records the call.
    async fn on_module_init(&self) -> Result<()> {
        self.journal.add("init");
        Ok(())
    }
}

/// Pipe with a dependency.
#[injectable]
struct JournalPipe {
    journal: Arc<Journal>,
}

impl PipeTransform for JournalPipe {
    type Output = Value;

    /// Records the value and returns it unchanged.
    async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<Value> {
        self.journal.add(format!("pipe {value}"));
        Ok(value)
    }
}

/// Controller with enhancers.
#[injectable]
struct EnhancedController {
    journal: Arc<Journal>,
}

#[controller]
impl EnhancedController {
    /// Records the event.
    #[event_pattern("created")]
    #[use_guards(RoleGuard)]
    #[set_metadata(ROLE, "admin")]
    fn created(&self, #[payload("id", JournalPipe)] id: Value) {
        self.journal.add(format!("handler {id}"));
    }

    /// Returns the journal.
    #[message_pattern("journal")]
    fn journal(&self) -> Vec<String> {
        self.journal.0.lock().unwrap().clone()
    }
}

/// Module of [`EnhancedController`].
#[module(controllers = [EnhancedController], providers = [Journal])]
struct EnhancedModule;

/// MK1-c: enhancer classes are injected, applied and searched for hooks, on event handlers too.
#[tokio::test]
async fn mk1_c_enhancers() {
    let router = serve::<EnhancedModule>().await;
    let event = json!({ "id": 7 });
    router.event(&json!("created"), event, Origin("test")).await;
    let journal = ask(&router, json!("journal"), Value::Null).await;
    let expected = json!([
        "init",
        "guard Some(\"admin\") created",
        "pipe 7",
        "handler 7"
    ]);
    assert_eq!(journal, Ok(expected));
}

/// Pattern given by a constant.
const CONSTANT: &str = "constant";

/// Builds a pattern.
fn versioned(name: &str) -> String {
    format!("{name}.v1")
}

/// Controller for the forms of a pattern.
#[injectable]
struct PatternsController;

#[controller]
impl PatternsController {
    /// A constant.
    #[message_pattern(CONSTANT)]
    fn constant(&self) -> u8 {
        1
    }

    /// A JSON object.
    #[message_pattern(json!({ "cmd": "sum", "area": "math" }))]
    fn object(&self) -> u8 {
        2
    }

    /// A constant in braces, for events and with a path in the attribute.
    #[pravel::event_pattern({ CONSTANT })]
    fn braces(&self) {}

    /// A function call.
    #[message_pattern(versioned("sum"))]
    fn call(&self) -> u8 {
        3
    }
}

/// Module of [`PatternsController`].
#[module(controllers = [PatternsController])]
struct PatternsModule;

/// MK2-a: a pattern is any expression that converts into `Pattern`.
#[tokio::test]
async fn mk2_a_patterns() {
    let router = serve::<PatternsModule>().await;
    for (pattern, expected) in [
        (json!("constant"), 1),
        (json!({ "area": "math", "cmd": "sum" }), 2),
        (json!("sum.v1"), 3),
    ] {
        let answer = ask(&router, pattern.clone(), Value::Null).await;
        assert_eq!(answer, Ok(json!(expected)), "{pattern}");
    }
    assert_eq!(router.patterns().count(), 4);
}

/// Payload with one field.
#[derive(Deserialize)]
struct User {
    name: String,
}

/// Reusable parameter decorator that names the handler.
fn handler_name() -> impl ParamSource<Output = String> {
    custom(|ctx| Ok(ctx.get_handler().name().to_owned())).to::<String>()
}

/// Controller for the sources of parameters.
#[injectable]
struct SourcesController;

#[controller]
impl SourcesController {
    /// Reads the payload in every way, and everything around it.
    #[message_pattern("sources")]
    #[allow(clippy::too_many_arguments)]
    async fn sources(
        self: Arc<Self>,
        #[payload] User { name }: User,
        #[payload("id")] id: i64,
        #[payload("id", Identity, ParseIntPipe)] piped: i64,
        #[payload(ToDto::<User>::new())] dto: User,
        #[payload("missing")] missing: Option<String>,
        #[ctx] Origin(origin): Origin,
        #[context] ctx: ExecutionContext,
        #[custom(handler_name())] handler: String,
    ) -> Result<String> {
        let class = ctx.get_class().name();
        let dto = dto.name;
        Ok(format!(
            "{name} {id} {piped} {dto} {missing:?} {origin} {class} {handler}"
        ))
    }
}

/// Module of [`SourcesController`].
#[module(controllers = [SourcesController])]
struct SourcesModule;

/// MK2-b: each source gives the declared value.
#[tokio::test]
async fn mk2_b_sources() {
    let router = serve::<SourcesModule>().await;
    let data = json!({ "name": "Ann", "id": 4 });
    let answer = ask(&router, json!("sources"), data).await;
    let expected = "Ann 4 4 Ann None test SourcesController sources";
    assert_eq!(answer, Ok(json!(expected)));
}

/// Functions of the user with the names of the builder functions.
mod same_names {
    use super::*;

    /// Declares functions that must not be called.
    macro_rules! traps {
        ($($name:ident),+) => {$(
            /// Fails the test when generated code calls it.
            #[allow(dead_code)]
            fn $name() {
                panic!("called by generated code");
            }
        )+};
    }
    traps!(
        message_pattern,
        event_pattern,
        payload,
        payload_field,
        rpc_context
    );

    /// Controller next to the functions.
    #[injectable]
    struct NamesController;

    #[controller]
    impl NamesController {
        /// Has parameters with the names of builder functions.
        #[message_pattern("names")]
        fn names(&self, #[payload] payload: Value, #[payload("a")] payload_field: u8) -> String {
            format!("{payload} {payload_field}")
        }

        /// Has a parameter with the name of its attribute.
        #[event_pattern("names")]
        fn event(&self, #[ctx] ctx: Origin) {
            assert_eq!(ctx.0, "test");
        }
    }

    /// Module of [`NamesController`].
    #[module(controllers = [NamesController])]
    struct NamesModule;

    /// MK5-a: generated code calls the functions of `pravel`, not those of the user.
    #[tokio::test]
    async fn mk5_a_functions_of_the_user() {
        let router = serve::<NamesModule>().await;
        let answer = ask(&router, json!("names"), json!({ "a": 1 })).await;
        assert_eq!(answer, Ok(json!("{\"a\":1} 1")));
        assert_eq!(router.patterns().count(), 2);
    }
}

/// Controller whose message handler has a custom decorator.
#[injectable]
struct GuardedController;

#[controller]
impl GuardedController {
    /// Is refused by the guard of its decorator.
    #[message_pattern("guarded")]
    #[apply(Decorators::new().use_guards(Nobody))]
    fn guarded(&self) -> u8 {
        1
    }
}

/// Guard that refuses everything.
struct Nobody;

impl CanActivate for Nobody {
    /// Refuses the call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(false)
    }
}

/// Lists the controller.
#[module(controllers = [GuardedController])]
struct GuardedModule;

/// CD3: the guard of `#[apply]` runs for a message.
#[tokio::test]
async fn cd3_apply_on_a_message_handler() {
    let router = serve::<GuardedModule>().await;
    let error = ask(&router, json!("guarded"), Value::Null).await;
    assert!(error.unwrap_err().to_string().contains("Forbidden"));
}

/// SF1-b: handlers without a receiver.
mod no_receiver {
    use super::*;

    /// Counts events.
    #[controller]
    impl Counter {
        fn constructor(count: Mutex<u64>);

        /// Uses `self`.
        #[event_pattern("add")]
        fn add(#[payload] n: u64) {
            *self.count.lock().unwrap() += n;
        }

        /// Uses `self`.
        #[message_pattern("total")]
        async fn total() -> u64 {
            *self.count.lock().unwrap()
        }

        /// Does not use `self`.
        #[message_pattern("echo")]
        fn echo(#[payload] text: String) -> String {
            text
        }
    }

    /// Lists the controller.
    #[module(controllers = [Counter], providers = [{ provide: Mutex<u64>, use_value: Mutex::new(1) }])]
    struct App;

    /// The handlers run, with their dependency.
    #[tokio::test]
    async fn handlers_run() {
        let router = serve::<App>().await;
        router.event(&json!("add"), json!(4), Origin("test")).await;
        assert_eq!(
            ask(&router, json!("total"), Value::Null).await,
            Ok(json!(5))
        );
        assert_eq!(
            ask(&router, json!("echo"), json!("a")).await,
            Ok(json!("a"))
        );
    }
}

/// Has a rule.
#[derive(Deserialize)]
struct Positive {
    n: i64,
}

impl pravel::Validate for Positive {
    /// `n` is positive.
    fn validate(&self) -> Vec<String> {
        let broken = (self.n <= 0).then(|| "n must be positive".to_owned());
        broken.into_iter().collect()
    }
}

/// Source that gives the pattern of the message.
fn pattern() -> impl pravel::ParamSource<Output = String> {
    pravel::custom_typed(|ctx| Ok(ctx.switch_to_rpc()?.get_pattern().to_string()))
}

/// Reads messages with a source of its own and a type with rules.
#[controller]
impl PositiveController {
    /// Returns both.
    #[message_pattern("positive")]
    fn positive(#[pattern] pattern: String, #[payload] data: Positive) -> String {
        format!("{pattern} {}", data.n)
    }
}

/// Lists the controller.
#[module(controllers = [PositiveController])]
struct PositiveModule;

/// PV-R1, PV-R7: a message handler takes named sources, and its payload is validated.
#[tokio::test]
async fn named_source_and_validated_payload() {
    let router = serve::<PositiveModule>().await;
    let answer = ask(&router, json!("positive"), json!({ "n": 3 })).await;
    assert!(answer.unwrap().as_str().unwrap().ends_with(" 3"));
    let error = ask(&router, json!("positive"), json!({ "n": 0 })).await;
    // As in NestJS, the caller does not see an HTTP exception.
    let expected = json!({ "status": "error", "message": "Internal server error" });
    assert_eq!(error, Err(expected));
}

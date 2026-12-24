//! Gateways (WS of `docs/design/0.6-tests.md`) over real sockets, written with `#[gateway]` and run on the Axum
//! platform with a browser-like client (`tokio-tungstenite`).
//!
//! NestJS 12.7.4 is the reference, from its sources: the frame of the `exception` event, with the event and data
//! that caused it as `cause`, is `BaseWsExceptionFilter` (`websockets/exceptions/base-ws-exception-filter.js`,
//! `handleError`, `handleUnknownError`); the message of a refused guard is `ws-context-creator.js:90`
//! (`new WsException(FORBIDDEN_MESSAGE)`); a `WsException` whose error is an object is sent as it is.
//!
//! Every test creates its own application on a free port and runs on its own thread, so the journal of `record`
//! belongs to the test. The handlers run on the thread of the test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use pravel::{App, AppError, AxumAdapter, Export, ShutdownHandle, prelude::*};
use pravel_parity::*;
use pravel_websockets::{
    WebSocketModule, WsAdapter, WsClient, WsException, WsResponse, WsServer, gateway,
    message_body_field,
};
use serde::Deserialize;
use serde_json::json;
use tokio::{net::TcpStream, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message as Frame, client::IntoClientRequest, http::HeaderValue},
};

/// How long a test waits for a frame that must come.
const PATIENCE: Duration = Duration::from_secs(20);

/// A browser-like client: the text frames it reads are JSON, and pings and pongs are not seen.
struct Client(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Client {
    /// Connects to `/ws` with the headers given.
    async fn open(address: SocketAddr, headers: &[(&str, &str)]) -> Self {
        let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
        for (name, value) in headers {
            let name = pravel::HeaderName::from_bytes(name.as_bytes()).unwrap();
            request
                .headers_mut()
                .insert(name, HeaderValue::from_str(value).unwrap());
        }
        Self(connect_async(request).await.unwrap().0)
    }

    /// Connects without headers.
    async fn connect(address: SocketAddr) -> Self {
        Self::open(address, &[]).await
    }

    /// Sends `{ "event": event, "data": data }`.
    async fn send(&mut self, event: &str, data: Value) {
        let text = json!({ "event": event, "data": data }).to_string();
        self.0.send(Frame::text(text)).await.unwrap();
    }

    /// Returns the next frame, or `None` when the connection has ended.
    async fn frame(&mut self) -> Option<Frame> {
        loop {
            match timeout(PATIENCE, self.0.next()).await.unwrap() {
                Some(Ok(Frame::Ping(_) | Frame::Pong(_))) => {}
                Some(Ok(frame)) => return Some(frame),
                Some(Err(_)) | None => return None,
            }
        }
    }

    /// Returns the JSON of the next text frame.
    async fn next(&mut self) -> Value {
        match self.frame().await {
            Some(Frame::Text(text)) => serde_json::from_str(text.as_str()).unwrap(),
            other => panic!("expected a text frame, got {other:?}"),
        }
    }

    /// Returns the code of the next close frame.
    async fn close_code(&mut self) -> u16 {
        match self.frame().await {
            Some(Frame::Close(Some(frame))) => frame.code.into(),
            other => panic!("expected a close frame, got {other:?}"),
        }
    }

    /// Sends an event and returns the next frame.
    async fn ask(&mut self, event: &str, data: Value) -> Value {
        self.send(event, data).await;
        self.next().await
    }

    /// Checks that nothing is waiting: the answer to a `ping` is the next frame.
    async fn quiet(&mut self) {
        assert_eq!(self.ask("ping", Value::Null).await, json!("pong"));
    }
}

/// A server on a free port.
struct Node {
    address: SocketAddr,
    stop: ShutdownHandle,
    done: JoinHandle<Result<(), AppError>>,
}

impl Node {
    /// Starts `M` with `adapter`, after `tune` has set the application up. Returns the node and what `tune` returned.
    async fn start_with<M: Module + Export<WsServer>, T>(
        adapter: WsAdapter,
        tune: impl FnOnce(&mut App<M, AxumAdapter>) -> T,
    ) -> (Self, T) {
        let mut app = launch::<M>().await;
        let tuned = tune(&mut app);
        let server = app.get::<WsServer>();
        adapter.attach(&mut app, server).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stop = app.shutdown_handle();
        let done = tokio::spawn(app.listen(listener));
        let node = Self {
            address,
            stop,
            done,
        };
        (node, tuned)
    }

    /// Starts `M` with the default adapter at `/ws`.
    async fn start<M: Module + Export<WsServer>>() -> Self {
        Self::start_with::<M, ()>(WsAdapter::new("/ws"), |_| ())
            .await
            .0
    }

    /// Stops the node and waits until `listen` has returned. Fails the test when it returned an error.
    async fn stop(self) {
        self.stop.shutdown();
        within("listen returns", self.done).await.unwrap().unwrap();
    }
}

/// Waits until the journal has `event`, and returns everything recorded up to then.
async fn wait_for(event: &str) -> Vec<String> {
    let mut seen = Vec::new();
    within("the journal", async {
        loop {
            seen.extend(take_journal());
            if seen.iter().any(|recorded| recorded == event) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    seen
}

/// Keeps the events of the journal that start with one of the prefixes.
fn only(events: &[String], prefixes: &[&str]) -> Vec<String> {
    let wanted = |event: &&String| prefixes.iter().any(|prefix| event.starts_with(prefix));
    events.iter().filter(wanted).cloned().collect()
}

/// Data of the `dto` event.
#[derive(Deserialize)]
struct Dto {
    name: String,
}

/// Guard that refuses everything.
#[injectable]
pub struct Deny;

impl CanActivate for Deny {
    /// Refuses.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(false)
    }
}

/// Guard that records the kind of context it runs in.
#[injectable]
pub struct Kind;

impl CanActivate for Kind {
    /// Records the kind and allows.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        record(format!("context {:?}", ctx.get_type()));
        Ok(true)
    }
}

/// Number of messages that reached `slow`, and what lets them go.
struct Slow {
    gate: Gate,
}

impl Slow {
    /// Creates a gate that is closed.
    fn new() -> Self {
        Self {
            gate: Gate::default(),
        }
    }
}

/// The gateway of the basic scenarios.
#[injectable]
struct Echo {
    server: Arc<WsServer>,
    slow: Arc<Slow>,
}

#[gateway]
impl Echo {
    /// Records the client, and greets it with its id.
    #[handle_connection]
    async fn on_connect(&self, client: WsClient) -> Result<()> {
        record(format!("connect {}", client.id()));
        client.emit("welcome", client.id()).await
    }

    /// Records the client that left.
    #[handle_disconnect]
    async fn on_leave(&self, client: WsClient) {
        record(format!("disconnect {}", client.id()));
    }

    /// Answers a question that has no side effect, so that a test can tell that nothing else is on its way.
    #[subscribe_message("ping")]
    fn ping(&self) -> &'static str {
        "pong"
    }

    /// WS1-a: returns `n + 1`.
    #[subscribe_message("events")]
    fn events(&self, #[message_body("n")] n: i64) -> i64 {
        n + 1
    }

    /// WS1-b: names the event of its reply.
    #[subscribe_message("sum")]
    fn sum(&self, #[message_body("a")] a: i64, #[message_body("b")] b: i64) -> WsResponse<i64> {
        WsResponse::new("sum", a + b)
    }

    /// WS1-c: sends nothing.
    #[subscribe_message("nothing")]
    fn nothing(&self) {
        record("nothing");
    }

    /// WS3: reads a field that must be a number.
    #[subscribe_message("field")]
    fn field(&self, #[message_body("id")] id: i64) -> i64 {
        id
    }

    /// WS3: reads the whole data as a struct, so a parameter without an attribute is the body (WS-I2).
    #[subscribe_message("dto")]
    fn dto(&self, dto: Dto) -> String {
        dto.name
    }

    /// WS3: returns the id of the client, which a parameter of type `WsClient` gets without an attribute (WS-I1).
    #[subscribe_message("who")]
    fn who(&self, client: WsClient) -> String {
        client.id().to_string()
    }

    /// WS2-b: a guard refuses.
    #[subscribe_message("deny")]
    #[use_guards(Deny)]
    fn deny(&self) {
        record("deny handler");
    }

    /// WS2-c: fails with a `WsException` that has a message.
    #[subscribe_message("bad")]
    fn bad(&self) -> Result<()> {
        Err(WsException::new("bad").into())
    }

    /// WS2-c: fails with a `WsException` that holds an object.
    #[subscribe_message("object")]
    fn object(&self) -> Result<()> {
        Err(WsException::new(json!({ "code": 7, "hint": "x" })).into())
    }

    /// WS2-c: fails with an error that is not a `WsException`.
    #[subscribe_message("missing")]
    fn missing(&self) -> Result<()> {
        Err(NotFoundException::new("secret detail").into())
    }

    /// WS4: waits at the gate of the test, then answers with its text.
    #[subscribe_message("slow")]
    async fn slow(&self, #[message_body("text")] text: String) -> String {
        self.slow.gate.pass().await;
        text
    }

    /// WS6: sends an event to everyone.
    #[subscribe_message("shout")]
    async fn shout(&self, #[message_body("text")] text: String) -> Result<()> {
        self.server.broadcast("shout", text).await
    }
}

/// An HTTP route in the application of the gateway, for WS6.
#[injectable]
struct SayController {
    server: Arc<WsServer>,
}

#[controller("say")]
impl SayController {
    /// Broadcasts the text to every client of the gateway.
    #[post(":text")]
    async fn say(&self, #[param("text")] text: String) -> Result<&'static str> {
        self.server.broadcast("said", text).await?;
        Ok("sent")
    }
}

/// Root module of [`Echo`].
#[module(
    imports = [WebSocketModule],
    controllers = [Echo, SayController],
    providers = [{ provide: Slow, use_value: Slow::new() }],
    exports = [WsServer, Slow],
)]
struct EchoModule;

/// WS1-a: `{"event":"events","data":{"n":1}}` is answered with the frame `2`. WS1-b: a `WsResponse` names its
/// event. WS1-c: a handler that returns `()` sends nothing.
#[tokio::test]
async fn ws1_replies() {
    let node = Node::start::<EchoModule>().await;
    let mut client = Client::connect(node.address).await;
    assert_eq!(client.next().await["event"], "welcome");
    assert_eq!(client.ask("events", json!({ "n": 1 })).await, json!(2));
    let sum = client.ask("sum", json!({ "a": 1, "b": 2 })).await;
    assert_eq!(sum, json!({ "event": "sum", "data": 3 }));
    client.send("nothing", Value::Null).await;
    client.quiet().await;
    assert!(take_journal().contains(&"nothing".to_owned()));
    drop(client);
    node.stop().await;
}

/// WS1-d (WS-R2): an unknown event, text that is not JSON, JSON that is not a message, and a binary frame are
/// ignored, and the connection stays open.
#[tokio::test]
async fn ws1_d_garbage_is_ignored() {
    let node = Node::start::<EchoModule>().await;
    let mut client = Client::connect(node.address).await;
    client.next().await;
    client.send("no such event", json!(1)).await;
    for text in [
        "not json",
        "[1,2]",
        r#"{"event":5,"data":1}"#,
        r#"{"data":1}"#,
        "null",
    ] {
        client.0.send(Frame::text(text)).await.unwrap();
    }
    client
        .0
        .send(Frame::binary(vec![1_u8, 2, 3]))
        .await
        .unwrap();
    client.quiet().await;
    assert_eq!(client.ask("events", json!({ "n": 4 })).await, json!(5));
    drop(client);
    node.stop().await;
}

/// WS2-b (`ws-context-creator.js:90`): a refused guard is the `exception` event with the message
/// `Forbidden resource`, and the event and data that caused it, as `BaseWsExceptionFilter` sends them. The handler
/// does not run.
#[tokio::test]
async fn ws2_b_a_refused_guard() {
    let node = Node::start::<EchoModule>().await;
    let mut client = Client::connect(node.address).await;
    client.next().await;
    let frame = client.ask("deny", json!({ "x": 1 })).await;
    let cause = json!({ "pattern": "deny", "data": { "x": 1 } });
    let data = json!({ "status": "error", "message": "Forbidden resource", "cause": cause });
    assert_eq!(frame, json!({ "event": "exception", "data": data }));
    client.quiet().await;
    assert!(!take_journal().contains(&"deny handler".to_owned()));
    drop(client);
    node.stop().await;
}

/// WS2-c (`base-ws-exception-filter.js`): a `WsException` with a message gives `message`; one that holds an object
/// is sent as that object, without a cause; any other error is hidden behind `Internal server error`.
#[tokio::test]
async fn ws2_c_errors_of_handlers() {
    let node = Node::start::<EchoModule>().await;
    let mut client = Client::connect(node.address).await;
    client.next().await;
    let bad = client.ask("bad", json!(1)).await;
    let cause = json!({ "pattern": "bad", "data": 1 });
    let data = json!({ "status": "error", "message": "bad", "cause": cause });
    assert_eq!(bad, json!({ "event": "exception", "data": data }));
    let object = client.ask("object", Value::Null).await;
    let data = json!({ "code": 7, "hint": "x" });
    assert_eq!(object, json!({ "event": "exception", "data": data }));
    let missing = client.ask("missing", json!("m")).await;
    let cause = json!({ "pattern": "missing", "data": "m" });
    let data = json!({ "status": "error", "message": "Internal server error", "cause": cause });
    assert_eq!(missing, json!({ "event": "exception", "data": data }));
    client.quiet().await;
    drop(client);
    node.stop().await;
}

/// WS2-c with `include_cause(false)`: the exception carries `status` and `message` only.
#[tokio::test]
async fn ws2_c_without_the_cause() {
    let adapter = WsAdapter::new("/ws").include_cause(false);
    let (node, ()) = Node::start_with::<EchoModule, ()>(adapter, |_| ()).await;
    let mut client = Client::connect(node.address).await;
    client.next().await;
    let bad = client.ask("bad", json!(1)).await;
    let data = json!({ "status": "error", "message": "bad" });
    assert_eq!(bad, json!({ "event": "exception", "data": data }));
    drop(client);
    node.stop().await;
}

/// WS3: a field of the data, a struct that lacks a field, and the client that sent the message. A value that does
/// not fit gives an `exception` event with the message of the decoder, and the connection goes on.
#[tokio::test]
async fn ws3_arguments() {
    let node = Node::start::<EchoModule>().await;
    let mut client = Client::connect(node.address).await;
    let welcome = client.next().await;
    assert_eq!(client.ask("field", json!({ "id": 7 })).await, json!(7));
    assert_eq!(
        client.ask("dto", json!({ "name": "Tom" })).await,
        json!("Tom")
    );
    assert_eq!(client.ask("who", Value::Null).await, welcome["data"]);

    for (event, data) in [
        ("field", json!({ "id": "seven" })),
        ("field", json!({})),
        ("dto", json!({})),
        ("dto", json!("not an object")),
    ] {
        let frame = client.ask(event, data.clone()).await;
        assert_eq!(frame["event"], "exception", "{event} {data}");
        assert_eq!(frame["data"]["status"], "error", "{event} {data}");
        let message = frame["data"]["message"].as_str().unwrap();
        assert!(
            !message.is_empty() && message != "Internal server error",
            "{message}"
        );
        assert_eq!(frame["data"]["cause"]["pattern"], event);
    }
    client.quiet().await;
    drop(client);
    node.stop().await;
}

/// WS5-a: `handle_connection` and `handle_disconnect` run once each, with the client.
#[tokio::test]
async fn ws5_a_hooks() {
    let node = Node::start::<EchoModule>().await;
    let mut client = Client::connect(node.address).await;
    let welcome = client.next().await;
    let id = welcome["data"].as_str().unwrap().to_owned();
    client.0.close(None).await.unwrap();
    drop(client);
    let events = wait_for(&format!("disconnect {id}")).await;
    assert_eq!(
        events,
        [format!("connect {id}"), format!("disconnect {id}")]
    );
    node.stop().await;
}

/// WS4 (WS-R6): the messages of one client run one after another, so the reply of the second waits for the first,
/// and a second client is not held up.
#[tokio::test]
async fn ws4_messages_of_one_client_are_in_order() {
    let (node, slow) =
        Node::start_with::<EchoModule, _>(WsAdapter::new("/ws"), |app| app.get::<Slow>()).await;
    let mut first = Client::connect(node.address).await;
    let mut second = Client::connect(node.address).await;
    first.next().await;
    second.next().await;
    first.send("slow", json!({ "text": "one" })).await;
    first.send("ping", Value::Null).await;
    slow.gate.reached(1).await;
    // The other client is served while the first one waits.
    second.quiet().await;
    slow.gate.open(1);
    assert_eq!(first.next().await, json!("one"));
    assert_eq!(first.next().await, json!("pong"));
    drop(first);
    drop(second);
    node.stop().await;
}

/// WS5-b (WS-R7, a recorded deviation: NestJS says `handleConnection` is not a gate): a guard on `handle_connection`
/// that refuses closes the connection with 1008 after an `exception` event, and neither hook runs.
#[tokio::test]
async fn ws5_b_a_guard_on_the_connection() {
    let node = Node::start::<GatedModule>().await;
    let mut client = Client::connect(node.address).await;
    // The client is told why (an `exception` event with the message of a refused guard), then the socket closes.
    let told = client.next().await;
    assert_eq!(told["event"], "exception");
    assert_eq!(told["data"]["message"], "Forbidden resource");
    assert_eq!(client.close_code().await, 1008);
    assert!(client.frame().await.is_none());
    assert!(take_journal().is_empty());
    drop(client);
    node.stop().await;
}

/// A gateway whose connection hook is refused by a guard.
#[injectable]
struct Gated;

#[gateway]
impl Gated {
    /// Never runs.
    #[handle_connection]
    #[use_guards(Deny)]
    fn on_connect(&self, _client: WsClient) {
        record("connected");
    }

    /// Never runs.
    #[handle_disconnect]
    fn on_leave(&self, _client: WsClient) {
        record("disconnected");
    }
}

/// Root module of [`Gated`].
#[module(imports = [WebSocketModule], controllers = [Gated], exports = [WsServer])]
struct GatedModule;

/// WS6: `WsServer::broadcast` from an HTTP handler reaches the clients that are there. One client is gone, which is
/// not an error.
#[tokio::test]
async fn ws6_broadcast_from_http() {
    let node = Node::start::<EchoModule>().await;
    let mut clients = Vec::new();
    for _ in 0..3 {
        let mut client = Client::connect(node.address).await;
        client.next().await;
        clients.push(client);
    }
    let gone = clients.pop().unwrap();
    drop(gone);
    let answer = within("http", exchange(node.address, "POST", "/say/hi", &[])).await;
    assert_eq!((answer.status, answer.text()), (201, "sent"));
    for client in &mut clients {
        assert_eq!(
            client.next().await,
            json!({ "event": "said", "data": "hi" })
        );
        client.quiet().await;
    }
    drop(clients);
    node.stop().await;
}

/// WS7 (WS-R8): a stop request with a handler running: the handler finishes and its reply arrives, then the close
/// frame (1001, Going Away), and `listen` returns `Ok`.
#[tokio::test]
async fn ws7_shutdown_waits_for_the_handler() {
    let (node, slow) =
        Node::start_with::<EchoModule, _>(WsAdapter::new("/ws"), |app| app.get::<Slow>()).await;
    let mut client = Client::connect(node.address).await;
    client.next().await;
    client.send("slow", json!({ "text": "late" })).await;
    slow.gate.reached(1).await;
    node.stop.shutdown();
    slow.gate.open(1);
    assert_eq!(client.next().await, json!("late"));
    assert_eq!(client.close_code().await, 1001);
    within("listen returns", node.done).await.unwrap().unwrap();
}

/// The same events through three gateways: one written with every attribute, one that leaves out those the macro
/// infers (WS-I1 to WS-I3), and one written by hand.
mod forms {
    use pravel::{Controller, ControllerBuilder, Injectable};
    use pravel_websockets::{
        connected_socket, message_body, on_connection, on_disconnect, subscribe_message,
    };

    use super::*;

    /// With every attribute.
    pub mod written {
        use super::*;

        /// Root module.
        #[module(imports = [WebSocketModule], controllers = [Chat], exports = [WsServer])]
        pub struct App;

        /// The gateway.
        #[injectable]
        pub struct Chat;

        #[gateway]
        impl Chat {
            /// Records the client.
            #[handle_connection]
            fn on_connect(&self, #[connected_socket] client: WsClient) {
                record(format!("connect {}", client.id()));
            }

            /// Records the client.
            #[handle_disconnect]
            fn on_leave(&self, #[connected_socket] client: WsClient) {
                record(format!("disconnect {}", client.id()));
            }

            /// Returns `n + 1`.
            #[subscribe_message("events")]
            fn events(&self, #[message_body("n")] n: i64) -> i64 {
                n + 1
            }

            /// Reads a struct.
            #[subscribe_message("dto")]
            fn dto(&self, #[message_body] dto: Dto) -> String {
                dto.name
            }
        }
    }

    /// Without the attributes that the macro infers.
    pub mod inferred {
        use super::*;

        /// Root module.
        #[module(imports = [WebSocketModule], controllers = [Chat], exports = [WsServer])]
        pub struct App;

        /// The gateway.
        #[injectable]
        pub struct Chat;

        #[gateway]
        impl Chat {
            /// Records the client.
            #[handle_connection]
            fn on_connect(&self, client: WsClient) {
                record(format!("connect {}", client.id()));
            }

            /// Records the client.
            #[handle_disconnect]
            fn on_leave(&self, client: WsClient) {
                record(format!("disconnect {}", client.id()));
            }

            /// Returns `n + 1`.
            #[subscribe_message("events")]
            fn events(&self, #[message_body("n")] n: i64) -> i64 {
                n + 1
            }

            /// Reads a struct.
            #[subscribe_message("dto")]
            fn dto(&self, dto: Dto) -> String {
                dto.name
            }
        }
    }

    /// With the builders of the crate, no macro except the one of the module.
    pub mod by_hand {
        use super::*;

        /// Root module.
        #[module(imports = [WebSocketModule], controllers = [Chat], exports = [WsServer])]
        pub struct App;

        /// The gateway.
        pub struct Chat;

        impl Injectable for Chat {
            type Dependencies = ();

            /// Creates the gateway. Never fails.
            async fn inject((): ()) -> Result<Self> {
                Ok(Self)
            }
        }

        impl Controller for Chat {
            type Injectables = ();

            /// Declares the handlers.
            fn routes((): ()) -> ControllerBuilder<Self> {
                ControllerBuilder::new("")
                    .route(
                        on_connection()
                            .params((connected_socket(),))
                            .handler(Self::on_connect),
                    )
                    .route(
                        on_disconnect()
                            .params((connected_socket(),))
                            .handler(Self::on_leave),
                    )
                    .route(
                        subscribe_message("events")
                            .params((message_body_field("n").to::<i64>(),))
                            .handler(Self::events),
                    )
                    .route(
                        subscribe_message("dto")
                            .params((message_body().to::<Dto>(),))
                            .handler(Self::dto),
                    )
            }
        }

        impl Chat {
            /// Records the client.
            async fn on_connect(self: Arc<Self>, client: WsClient) -> Result<()> {
                record(format!("connect {}", client.id()));
                Ok(())
            }

            /// Records the client.
            async fn on_leave(self: Arc<Self>, client: WsClient) -> Result<()> {
                record(format!("disconnect {}", client.id()));
                Ok(())
            }

            /// Returns `n + 1`.
            async fn events(self: Arc<Self>, n: i64) -> Result<i64> {
                Ok(n + 1)
            }

            /// Reads a struct.
            async fn dto(self: Arc<Self>, dto: Dto) -> Result<String> {
                Ok(dto.name)
            }
        }
    }
}

/// Runs the events of WS1-a and WS3 against `M`, with a client that connects and leaves (WS5-a). Returns the frames
/// and the hooks, with the id of the client replaced by `<id>`.
async fn transcript<M: Module + Export<WsServer>>() -> (Vec<Value>, Vec<String>) {
    let node = Node::start::<M>().await;
    let mut client = Client::connect(node.address).await;
    let mut frames = Vec::new();
    for (event, data) in [
        ("events", json!({ "n": 1 })),
        ("events", json!({ "n": "x" })),
        ("dto", json!({ "name": "Tom" })),
        ("dto", json!({})),
    ] {
        frames.push(client.ask(event, data).await);
    }
    client.0.close(None).await.unwrap();
    drop(client);
    let mut hooks = Vec::new();
    within("both hooks", async {
        while hooks.len() < 2 {
            hooks.extend(take_journal());
            tokio::task::yield_now().await;
        }
    })
    .await;
    let ids: Vec<_> = hooks
        .iter()
        .map(|hook| hook.split_once(' ').unwrap().1.to_owned())
        .collect();
    assert_eq!(ids.first(), ids.get(1), "the same client");
    let hooks = hooks
        .iter()
        .map(|hook| hook.split_once(' ').unwrap().0.to_owned())
        .collect();
    node.stop().await;
    (frames, hooks)
}

/// WS9: the gateway with every attribute, the one without those that are inferred, and the one written by hand give
/// the same answers to WS1-a and WS3, and the same hooks for WS5-a.
#[tokio::test]
async fn ws9_three_forms_of_one_gateway() {
    let written = transcript::<forms::written::App>().await;
    assert_eq!(written.0[0], json!(2));
    assert_eq!(written.0[2], json!("Tom"));
    for failing in [1, 3] {
        assert_eq!(written.0[failing]["event"], "exception");
    }
    assert_eq!(written.1, ["connect", "disconnect"]);
    assert_eq!(written, transcript::<forms::inferred::App>().await);
    assert_eq!(written, transcript::<forms::by_hand::App>().await);
}

/// One recorded step of the pipeline at each level.
mod levels {
    use super::*;

    /// A gateway with two enhancers of every kind at its class level, and two at its method level.
    #[injectable]
    pub struct Ordered;

    #[gateway]
    #[use_guards(Kind, Step<'C', 1>)]
    #[use_interceptors(Step<'C', 1>)]
    #[use_pipes(Step<'C', 1>)]
    #[use_filters(Step<'C', 1>)]
    impl Ordered {
        /// Runs the whole pipeline.
        #[subscribe_message("ordered")]
        #[use_guards(Step<'M', 1>)]
        #[use_interceptors(Step<'M', 1>)]
        #[use_pipes(Step<'M', 1>)]
        fn ordered(
            &self,
            #[custom(message_body_field("n").pipe(Step::<'P', 1>))] n: Value,
        ) -> Value {
            record("handler");
            n
        }

        /// Fails, with a filter of its own.
        #[subscribe_message("fails")]
        #[use_filters(Step<'M', 1>)]
        fn fails(&self) -> Result<()> {
            Err(NotFoundException::default().into())
        }

        /// Fails, and the filter of the class answers.
        #[subscribe_message("fails_in_class")]
        fn fails_in_class(&self) -> Result<()> {
            Err(NotFoundException::default().into())
        }
    }

    /// A gateway without any filter of its own.
    #[injectable]
    pub struct Bare;

    #[gateway]
    impl Bare {
        /// Fails, and only a global filter can answer.
        #[subscribe_message("bare_fails")]
        fn bare_fails(&self) -> Result<()> {
            Err(NotFoundException::default().into())
        }
    }

    /// Root module of both.
    #[module(imports = [WebSocketModule], controllers = [Ordered, Bare], exports = [WsServer])]
    pub struct App;
}

/// An adapter with one component of each kind that is global to the gateways.
fn globals() -> WsAdapter {
    WsAdapter::new("/ws")
        .use_global_guards(Step::<'G', 1>)
        .use_global_guards(Kind)
        .use_global_interceptors(Step::<'G', 1>)
        .use_global_pipes(Step::<'G', 1>)
        .use_global_filters(Step::<'G', 1>)
}

/// WS2-a (P1, with a context of type `Custom("ws")`): guards run global, class, method; interceptors enter in that
/// order and leave in the opposite one; pipes run global, class, method, then those of the argument.
#[tokio::test]
async fn ws2_a_the_order_of_the_pipeline() {
    let (node, ()) = Node::start_with::<levels::App, ()>(globals(), |_| ()).await;
    let mut client = Client::connect(node.address).await;
    client.send("ordered", json!({ "n": 5 })).await;
    assert_eq!(client.next().await, json!(5));
    let events = take_journal();
    let expected = [
        "guard G1",
        "context Custom(\"ws\")",
        "guard C1",
        "context Custom(\"ws\")",
        "guard M1",
        "before G1",
        "before C1",
        "before M1",
        "pipe G1 Body(n)",
        "pipe C1 Body(n)",
        "pipe M1 Body(n)",
        "pipe P1 Body(n)",
        "handler",
        "after M1",
        "after C1",
        "after G1",
    ];
    // `Kind` is a class level guard too, so it runs once for the global one and once for the class: keep the order
    // of the others, and check where the contexts are.
    let kinds: Vec<_> = events.iter().filter(|e| e.starts_with("context")).collect();
    assert!(!kinds.is_empty() && kinds.iter().all(|kind| *kind == "context Custom(\"ws\")"));
    let steps: Vec<_> = events
        .iter()
        .filter(|e| !e.starts_with("context"))
        .collect();
    let wanted: Vec<_> = expected
        .iter()
        .filter(|e| !e.starts_with("context"))
        .collect();
    assert_eq!(steps, wanted, "{events:?}");
    drop(client);
    node.stop().await;
}

/// WS2-a with P7: the filter nearest to the handler answers, and only one runs: method, then class, then global.
#[tokio::test]
async fn ws2_a_the_nearest_filter_answers() {
    let (node, ()) = Node::start_with::<levels::App, ()>(globals(), |_| ()).await;
    let mut client = Client::connect(node.address).await;
    assert_eq!(client.ask("fails", Value::Null).await, json!("filter M1"));
    assert_eq!(
        client.ask("fails_in_class", Value::Null).await,
        json!("filter C1")
    );
    drop(client);
    node.stop().await;
}

/// WS2-a with P7: a gateway that has no filter at any level of its own is answered by the global filter of the
/// adapter.
#[tokio::test]
async fn ws2_a_the_global_filter_answers() {
    let (node, ()) = Node::start_with::<levels::App, ()>(globals(), |_| ()).await;
    let mut client = Client::connect(node.address).await;
    assert_eq!(
        client.ask("bare_fails", Value::Null).await,
        json!("filter G1")
    );
    drop(client);
    node.stop().await;
}

/// Root module with one component of each kind at the level of the application.
#[module(
    imports = [WebSocketModule],
    controllers = [Ordered2],
    providers = [
        { provide: APP_GUARD, use_class: Step<'A', 1> },
        { provide: APP_INTERCEPTOR, use_class: Step<'A', 1> },
        { provide: APP_PIPE, use_class: Step<'A', 1> },
        { provide: APP_FILTER, use_class: Step<'A', 1> },
    ],
    exports = [WsServer],
)]
struct AppConfigModule;

/// A gateway for the components of the application.
#[injectable]
struct Ordered2;

#[gateway]
impl Ordered2 {
    /// Runs the pipeline.
    #[subscribe_message("ordered")]
    fn ordered(&self, #[message_body("n")] n: Value) -> Value {
        record("handler");
        n
    }

    /// Fails.
    #[subscribe_message("fails")]
    fn fails(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// WS2-d: with `inherit_app_config(true)` the guards, interceptors, pipes and filters of the application run for
/// messages, before those of the adapter; with `false`, only those of the adapter do.
#[tokio::test]
async fn ws2_d_the_components_of_the_application() {
    for inherit in [true, false] {
        let adapter = WsAdapter::new("/ws")
            .inherit_app_config(inherit)
            .use_global_guards(Step::<'G', 1>)
            .use_global_interceptors(Step::<'G', 1>)
            .use_global_pipes(Step::<'G', 1>)
            .use_global_filters(Step::<'G', 1>);
        let (node, ()) = Node::start_with::<AppConfigModule, ()>(adapter, |_| ()).await;
        let mut client = Client::connect(node.address).await;
        assert_eq!(client.ask("ordered", json!({ "n": 2 })).await, json!(2));
        let events = take_journal();
        let steps = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let expected = if inherit {
            steps(&[
                "guard A1",
                "guard G1",
                "before A1",
                "before G1",
                "pipe A1 Body(n)",
                "pipe G1 Body(n)",
                "handler",
                "after G1",
                "after A1",
            ])
        } else {
            steps(&[
                "guard G1",
                "before G1",
                "pipe G1 Body(n)",
                "handler",
                "after G1",
            ])
        };
        assert_eq!(events, expected, "inherit_app_config({inherit})");
        let answer = client.ask("fails", Value::Null).await;
        // The filters of the adapter are tried before those of the application (P1.1), and one answers.
        assert_eq!(answer, json!("filter G1"), "inherit_app_config({inherit})");
        let events = only(&take_journal(), &["filter"]);
        assert_eq!(events, ["filter G1"], "inherit_app_config({inherit})");
        drop(client);
        node.stop().await;
    }
}

/// Counts the tickets of one application.
#[derive(Default)]
struct Tickets {
    created: AtomicUsize,
    dropped: AtomicUsize,
}

/// A value that exists for one message.
struct Ticket {
    number: usize,
    tickets: Arc<Tickets>,
}

impl Drop for Ticket {
    /// Counts the drop.
    fn drop(&mut self) {
        self.tickets.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

#[injectable(scope = REQUEST)]
impl Ticket {
    /// Takes the next number.
    fn new(tickets: Arc<Tickets>) -> Self {
        let number = tickets.created.fetch_add(1, Ordering::SeqCst) + 1;
        Self { number, tickets }
    }
}

/// A gateway with a request-scoped argument.
#[injectable]
struct Booth;

#[gateway]
impl Booth {
    /// Asks for the value twice in one message.
    #[subscribe_message("ticket")]
    fn ticket(
        &self,
        #[request_scoped] first: Arc<Ticket>,
        #[request_scoped] second: Arc<Ticket>,
    ) -> (usize, bool) {
        (first.number, Arc::ptr_eq(&first, &second))
    }
}

/// Root module of [`Booth`].
#[module(
    imports = [WebSocketModule],
    controllers = [Booth],
    providers = [{ provide: Tickets, use_value: Tickets::default() }, RequestProvider<Ticket>],
    exports = [WsServer, Tickets],
)]
struct BoothModule;

/// WS8 (WS-R9, RS-R5): each message has its own instance, both arguments of a message share it, and it is dropped
/// when the message is done. NestJS gives one instance per connection; this is the recorded deviation.
#[tokio::test]
async fn ws8_one_instance_per_message() {
    let (node, tickets) =
        Node::start_with::<BoothModule, _>(WsAdapter::new("/ws"), |app| app.get::<Tickets>()).await;
    let mut client = Client::connect(node.address).await;
    let mut other = Client::connect(node.address).await;
    assert_eq!(client.ask("ticket", Value::Null).await, json!([1, true]));
    assert_eq!(client.ask("ticket", Value::Null).await, json!([2, true]));
    assert_eq!(other.ask("ticket", Value::Null).await, json!([3, true]));
    within("tickets dropped", async {
        while tickets.dropped.load(Ordering::SeqCst) < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(tickets.created.load(Ordering::SeqCst), 3);
    drop(client);
    drop(other);
    node.stop().await;
}

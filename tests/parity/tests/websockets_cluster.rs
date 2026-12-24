//! Gateways on several nodes (WM of `docs/design/0.6-tests.md`): what a user of two servers in one process sees,
//! written with `#[gateway]` and a browser-like client over real sockets. The servers share one `MemoryBroker`
//! and one `MemorySessionStore`; there is no Redis.
//!
//! The recovery protocol is written from the documentation of the crate and the spec only, as a browser would use
//! it: the first frame of a connection is `{"event":"pravel:recover","data":{"token":..,"offset":..}}`, the
//! server answers `pravel:session` with `id`, `token` and `recovered`, and frames sent to several clients carry an
//! `offset` that the client sends back, the highest it has seen, when it reconnects.
//!
//! Unlike "abort the task" of the spec, a crashed node here runs on a runtime of its own that is dropped: aborting
//! the task of `listen` leaves the tasks of its connections running, which is not what a crash looks like.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::{net::SocketAddr, sync::Mutex, time::Duration};

use futures_util::{SinkExt, StreamExt};
use pravel::{App, AppError, AxumAdapter, Export, ShutdownHandle, prelude::*};
use pravel_parity::*;
use pravel_websockets::{
    MemoryBroker, MemorySessionStore, Recovery, WebSocketModule, WsAdapter, WsClient, WsServer,
    gateway,
};
use serde_json::json;
use tokio::{net::TcpStream, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message as Frame, client::IntoClientRequest, http::HeaderValue},
};

/// How long a test waits for a frame that must come.
const PATIENCE: Duration = Duration::from_secs(20);

/// A browser-like client. It remembers the offset of the last frame that had one, which is what a page sends back
/// when it reconnects.
struct Client {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    offset: Option<String>,
}

impl Client {
    /// Connects to `/ws` with the headers given, and sends no frame.
    async fn open(address: SocketAddr, headers: &[(&str, &str)]) -> Self {
        let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
        for (name, value) in headers {
            let name = pravel::HeaderName::from_bytes(name.as_bytes()).unwrap();
            request
                .headers_mut()
                .insert(name, HeaderValue::from_str(value).unwrap());
        }
        let socket = connect_async(request).await.unwrap().0;
        Self {
            socket,
            offset: None,
        }
    }

    /// Sends `{ "event": event, "data": data }`.
    async fn send(&mut self, event: &str, data: Value) {
        let text = json!({ "event": event, "data": data }).to_string();
        self.socket.send(Frame::text(text)).await.unwrap();
    }

    /// Sends the first frame of a connection with recovery on.
    async fn hello(&mut self, token: Option<&str>, offset: Option<&str>) {
        self.send(
            "pravel:recover",
            json!({ "token": token, "offset": offset }),
        )
        .await;
    }

    /// Returns the next frame, or `None` when the connection has ended.
    async fn frame(&mut self) -> Option<Frame> {
        loop {
            match timeout(PATIENCE, self.socket.next()).await.unwrap() {
                Some(Ok(Frame::Ping(_) | Frame::Pong(_))) => {}
                Some(Ok(frame)) => return Some(frame),
                Some(Err(_)) | None => return None,
            }
        }
    }

    /// Returns the JSON of the next text frame, and keeps its offset.
    async fn next(&mut self) -> Value {
        match self.frame().await {
            Some(Frame::Text(text)) => {
                let value: Value = serde_json::from_str(text.as_str()).unwrap();
                if let Some(offset) = value.get("offset").and_then(Value::as_str) {
                    self.offset = Some(offset.to_owned());
                }
                value
            }
            other => panic!("expected a text frame, got {other:?}"),
        }
    }

    /// Returns the code of the next close frame, skipping nothing: any other frame fails the test.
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

    /// Reads the answer to the hello.
    async fn session(&mut self) -> Value {
        let session = self.next().await;
        assert_eq!(session["event"], "pravel:session", "{session}");
        let data = session["data"].clone();
        if let Some(offset) = data["offset"].as_str() {
            self.offset = Some(offset.to_owned());
        }
        data
    }

    /// Returns what the gateway knows about this connection: `id`, `rooms`, `identity` and `recovered`.
    async fn me(&mut self) -> Value {
        self.ask("me", Value::Null).await
    }

    /// Checks that nothing is waiting: the answer to a `ping` is the next frame.
    async fn quiet(&mut self) {
        assert_eq!(self.ask("ping", Value::Null).await, json!("pong"));
    }
}

/// Connects with recovery on: sends the hello with the token and the offset and returns the client with the data of
/// `pravel:session`.
async fn join(
    address: SocketAddr,
    headers: &[(&str, &str)],
    token: Option<&str>,
    offset: Option<&str>,
) -> (Client, Value) {
    let mut client = Client::open(address, headers).await;
    client.hello(token, offset).await;
    let session = client.session().await;
    (client, session)
}

/// Connects again as a page does after a loss: with the token of the last session and the last offset it saw.
async fn rejoin(
    address: SocketAddr,
    headers: &[(&str, &str)],
    before: &Client,
    session: &Value,
) -> (Client, Value) {
    join(
        address,
        headers,
        session["token"].as_str(),
        before.offset.as_deref(),
    )
    .await
}

/// A server on a free port.
struct Node {
    address: SocketAddr,
    server: Arc<WsServer>,
    stop: ShutdownHandle,
    done: JoinHandle<Result<(), AppError>>,
}

impl Node {
    /// Starts `M` with `adapter`, after `tune` has set the application up.
    async fn start_with<M: Module + Export<WsServer>, T>(
        adapter: WsAdapter,
        tune: impl FnOnce(&mut App<M, AxumAdapter>) -> T,
    ) -> (Self, T) {
        let mut app = launch::<M>().await;
        let tuned = tune(&mut app);
        let server = app.get::<WsServer>();
        adapter.attach(&mut app, server.clone()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stop = app.shutdown_handle();
        let done = tokio::spawn(app.listen(listener));
        let node = Self {
            address,
            server,
            stop,
            done,
        };
        (node, tuned)
    }

    /// Starts the node of the scenarios, at `/ws`.
    async fn start(adapter: WsAdapter) -> Self {
        Self::start_with::<HubModule, ()>(adapter, |_| ()).await.0
    }

    /// Stops the node and waits until `listen` has returned.
    async fn stop(self) {
        self.stop.shutdown();
        within("listen returns", self.done).await.unwrap().unwrap();
    }
}

/// Starts a node on a runtime of its own, and returns the runtime: dropping it ends every task of the node at once,
/// with no close frame and no save of any session, as a crash does.
fn crashable(adapter: WsAdapter) -> (Node, tokio::runtime::Runtime) {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let node = runtime.block_on(Node::start(adapter));
        sender.send((node, runtime)).unwrap();
    });
    receiver.recv().unwrap()
}

/// What the nodes of a test share.
#[derive(Clone)]
struct Shared {
    broker: MemoryBroker,
    store: MemorySessionStore,
}

impl Shared {
    /// Creates a broker and a store.
    fn new() -> Self {
        Self {
            broker: MemoryBroker::new(),
            store: MemorySessionStore::new(),
        }
    }

    /// An adapter that uses the broker.
    fn adapter(&self) -> WsAdapter {
        WsAdapter::new("/ws").broker(self.broker.clone())
    }

    /// An adapter that uses the broker and recovery.
    fn recovering(&self) -> WsAdapter {
        self.adapter().recovery(self.recovery())
    }

    /// A recovery on the store, with a replay that is long enough for any test.
    fn recovery(&self) -> Recovery {
        Recovery::new(self.store.clone())
            .max_disconnection(Duration::from_secs(8))
            .max_replay(100_000)
    }
}

/// The gateway of the scenarios. It does what the headers of the handshake say, as an application that reads a
/// cookie would: `x-room` is a room to join and `x-user` is the identity.
#[injectable]
struct Hub {
    hold: Arc<Hold>,
}

/// What lets a connection hook go on, for the connections that ask to wait with `x-wait`.
struct Hold {
    gate: Gate,
}

#[gateway]
impl Hub {
    /// Joins the room and takes the identity that the handshake names.
    #[handle_connection]
    async fn on_connect(&self, client: WsClient) -> Result<()> {
        let header = |name: &str| {
            client
                .handshake()
                .headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        if header("x-wait").is_some() {
            self.hold.gate.pass().await;
        }
        if let Some(room) = header("x-room") {
            client.join(room);
        }
        if let Some(user) = header("x-user") {
            client.set_identity(user).await?;
        }
        Ok(())
    }

    /// Returns what is known of the connection.
    #[subscribe_message("me")]
    fn me(&self, client: WsClient) -> Value {
        let mut rooms: Vec<String> = client.rooms().iter().map(ToString::to_string).collect();
        rooms.sort();
        json!({
            "id": client.id(),
            "rooms": rooms,
            "identity": client.identity().map(|identity| identity.to_string()),
            "recovered": client.recovered(),
        })
    }

    /// Joins a room.
    #[subscribe_message("join")]
    fn join(&self, client: WsClient, room: String) -> &'static str {
        client.join(room);
        "joined"
    }

    /// Leaves a room.
    #[subscribe_message("leave")]
    async fn leave(&self, client: WsClient, room: String) -> Result<&'static str> {
        client.leave(&room).await?;
        Ok("left")
    }

    /// Closes the connection from the server, as `client.close()` does.
    #[subscribe_message("bye")]
    async fn bye(&self, client: WsClient) {
        client.close().await;
    }

    /// Answers a question that has no side effect.
    #[subscribe_message("ping")]
    fn ping(&self) -> &'static str {
        "pong"
    }

    /// Answers with a `WsException`, which has no offset.
    #[subscribe_message("boom")]
    fn boom(&self) -> Result<()> {
        Err(pravel_websockets::WsException::new("boom").into())
    }

    /// Sends to the client itself, which is not logged.
    #[subscribe_message("self")]
    async fn to_self(&self, client: WsClient) -> Result<()> {
        client.emit("self", 1).await
    }
}

/// Root module of [`Hub`].
#[module(
    imports = [WebSocketModule],
    controllers = [Hub],
    providers = [{ provide: Hold, use_value: Hold { gate: Gate::default() } }],
    exports = [WsServer, Hold],
)]
struct HubModule;

/// Connects a client without recovery to `node`, in the room and as the user given, and waits until the server
/// lists it.
async fn client_of(node: &Node, room: &str, user: &str) -> Client {
    let mut headers = Vec::new();
    if !room.is_empty() {
        headers.push(("x-room", room));
    }
    if !user.is_empty() {
        headers.push(("x-user", user));
    }
    let mut client = Client::open(node.address, &headers).await;
    // The answer to a message proves that the hooks have run.
    client.quiet().await;
    client
}

/// WM1-a: a broadcast from either node reaches the clients of both, once each.
#[tokio::test]
async fn wm1_a_a_broadcast_reaches_both_nodes() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let (mut on_a, mut on_b) = (client_of(&a, "", "").await, client_of(&b, "", "").await);
    // Across nodes there is no order (MN-F9), so the second emission waits until the first has arrived.
    b.server.broadcast("news", 1).await.unwrap();
    for client in [&mut on_a, &mut on_b] {
        assert_eq!(client.next().await, json!({ "event": "news", "data": 1 }));
    }
    a.server.broadcast("news", 2).await.unwrap();
    for client in [&mut on_a, &mut on_b] {
        assert_eq!(client.next().await, json!({ "event": "news", "data": 2 }));
        client.quiet().await;
    }
    drop((on_a, on_b));
    a.stop().await;
    b.stop().await;
}

/// WM1-b: without a broker, a node reaches only its own clients.
#[tokio::test]
async fn wm1_b_without_a_broker_a_node_is_alone() {
    let (a, b) = (
        Node::start(WsAdapter::new("/ws")).await,
        Node::start(WsAdapter::new("/ws")).await,
    );
    let (mut on_a, mut on_b) = (client_of(&a, "", "").await, client_of(&b, "", "").await);
    b.server.broadcast("news", 1).await.unwrap();
    assert_eq!(on_b.next().await["data"], 1);
    on_a.quiet().await;
    drop((on_a, on_b));
    a.stop().await;
    b.stop().await;
}

/// WM1-c: an emission marked `local` stays on the node that made it, even when there is a broker.
#[tokio::test]
async fn wm1_c_local_stays_on_the_node() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let (mut on_a, mut on_b) = (client_of(&a, "r", "").await, client_of(&b, "r", "").await);
    b.server.to("r").local().emit("here", 1).await.unwrap();
    assert_eq!(on_b.next().await["event"], "here");
    on_a.quiet().await;
    drop((on_a, on_b));
    a.stop().await;
    b.stop().await;
}

/// WM2-a: an emission to a room reaches its members on both nodes and nobody else.
#[tokio::test]
async fn wm2_a_rooms_span_the_nodes() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let mut members = [
        client_of(&a, "r", "").await,
        client_of(&b, "r", "").await,
        client_of(&b, "r", "").await,
    ];
    let mut outsider = client_of(&a, "s", "").await;
    b.server.to("r").emit("room", 1).await.unwrap();
    for member in &mut members {
        assert_eq!(member.next().await["data"], 1);
    }
    a.server.to("r").emit("room", 2).await.unwrap();
    for member in &mut members {
        assert_eq!(member.next().await["data"], 2);
        member.quiet().await;
    }
    outsider.quiet().await;
    drop((members, outsider));
    a.stop().await;
    b.stop().await;
}

/// WM2-b: `to("r").to("s")` reaches a client that is in both rooms once; `except` and `except_client` keep it out.
#[tokio::test]
async fn wm2_b_one_frame_for_two_rooms_and_exceptions() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let mut both = client_of(&a, "r", "").await;
    assert_eq!(both.ask("join", json!("s")).await, json!("joined"));
    let mut only_r = client_of(&b, "r", "").await;
    let mut only_s = client_of(&b, "s", "").await;
    b.server.to("r").to("s").emit("union", 1).await.unwrap();
    for client in [&mut both, &mut only_r, &mut only_s] {
        assert_eq!(client.next().await["data"], 1);
        client.quiet().await;
    }
    // Everyone in `r` except those in `s`: `both` is out.
    a.server
        .to("r")
        .except("s")
        .emit("except", 2)
        .await
        .unwrap();
    assert_eq!(only_r.next().await["data"], 2);
    only_r.quiet().await;
    both.quiet().await;
    only_s.quiet().await;
    // Everyone in `r` except one client, which lives on the other node.
    let id = only_r.me().await["id"].clone();
    let id = a
        .server
        .clients()
        .into_iter()
        .chain(b.server.clients())
        .find(|client| json!(client.id()) == id)
        .unwrap()
        .id();
    a.server
        .to("r")
        .except_client(id)
        .emit("except_client", 3)
        .await
        .unwrap();
    assert_eq!(both.next().await["data"], 3);
    both.quiet().await;
    only_r.quiet().await;
    drop((both, only_r, only_s));
    a.stop().await;
    b.stop().await;
}

/// WM2-c: `to_client` and `to_identity` reach a client or a user on the other node, and every connection of the
/// user.
#[tokio::test]
async fn wm2_c_a_client_and_an_identity_across_nodes() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let mut u1_on_a = client_of(&a, "", "u1").await;
    let mut u1_on_b = client_of(&b, "", "u1").await;
    let mut u2 = client_of(&b, "", "u2").await;
    a.server.to_identity("u1").emit("private", 1).await.unwrap();
    for client in [&mut u1_on_a, &mut u1_on_b] {
        assert_eq!(client.next().await["data"], 1);
        client.quiet().await;
    }
    u2.quiet().await;
    let target = a.server.clients().into_iter().next().unwrap().id();
    b.server.to_client(target).emit("direct", 2).await.unwrap();
    assert_eq!(u1_on_a.next().await["data"], 2);
    u1_on_a.quiet().await;
    u1_on_b.quiet().await;
    u2.quiet().await;
    drop((u1_on_a, u1_on_b, u2));
    a.stop().await;
    b.stop().await;
}

/// WM2-d: when a client leaves, its node forgets it in every room (`local_room`) and a later emission does not fail.
#[tokio::test]
async fn wm2_d_a_client_that_left_is_forgotten() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let (mut stays, leaves) = (client_of(&a, "r", "").await, client_of(&a, "r", "").await);
    assert_eq!(a.server.local_room("r").len(), 2);
    drop(leaves);
    within("the room empties", async {
        while a.server.local_room("r").len() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    b.server.to("r").emit("after", 1).await.unwrap();
    assert_eq!(stays.next().await["data"], 1);
    stays.quiet().await;
    assert!(b.server.local_room("r").is_empty());
    drop(stays);
    a.stop().await;
    b.stop().await;
}

/// WM5-a: the answer to the hello has an `id`, a `token` of 22 URL-safe characters, and `recovered` false for a
/// first connection; frames sent to several clients carry an `offset`, and replies do not.
#[tokio::test]
async fn wm5_a_the_session_frame() {
    let shared = Shared::new();
    let a = Node::start(shared.recovering()).await;
    let (mut client, session) = join(a.address, &[], None, None).await;
    let token = session["token"].as_str().unwrap();
    assert_eq!(token.len(), 22, "{token}");
    assert!(
        token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
    assert_eq!(session["recovered"], false);
    assert!(
        session["id"].is_string() || session["id"].is_number(),
        "{session}"
    );
    a.server.broadcast("news", 1).await.unwrap();
    let frame = client.next().await;
    assert_eq!(frame["event"], "news");
    assert!(frame["offset"].is_string(), "{frame}");
    let reply = client.ask("ping", Value::Null).await;
    assert_eq!(reply, json!("pong"));
    drop(client);
    a.stop().await;
}

/// WM5-b: a node that dies without a warning: the client reconnects to the other node with its token and the highest
/// offset it saw, and gets its id, its rooms, and the events it missed in the order they were sent, before any
/// live event, each once.
#[tokio::test]
async fn wm5_b_recovery_after_a_crash() {
    let shared = Shared::new();
    let (a, runtime) = crashable(shared.recovering());
    let b = Node::start(shared.recovering()).await;
    let headers = [("x-room", "r"), ("x-user", "u1")];
    let (mut client, session) = join(a.address, &headers, None, None).await;
    assert_eq!(session["recovered"], false);
    b.server.to("r").emit("first", 1).await.unwrap();
    assert_eq!(client.next().await["data"], 1);
    runtime.shutdown_background();
    b.server.to("r").emit("second", 2).await.unwrap();
    b.server.broadcast("third", 3).await.unwrap();
    b.server
        .to("elsewhere")
        .emit("not for it", 4)
        .await
        .unwrap();
    let (mut again, now) = rejoin(b.address, &[("x-user", "u1")], &client, &session).await;
    assert_eq!(now["recovered"], true, "{now}");
    assert_eq!(now["id"], session["id"]);
    for (event, n) in [("second", 2), ("third", 3)] {
        let frame = again.next().await;
        assert_eq!(
            (frame["event"].as_str(), &frame["data"]),
            (Some(event), &json!(n))
        );
    }
    // A live event comes after the replayed ones, and nothing is repeated.
    b.server.to("r").emit("live", 5).await.unwrap();
    assert_eq!(again.next().await["data"], 5);
    again.quiet().await;
    let me = again.me().await;
    assert_eq!(me["rooms"], json!(["r"]));
    assert_eq!(me["identity"], "u1");
    assert_eq!(me["recovered"], true);
    drop((client, again));
    b.stop().await;
}

/// WM5-c: a reconnection as another user gets a new session: another id, no rooms of the first one.
#[tokio::test]
async fn wm5_c_another_identity_gets_a_new_session() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (mut first, session) =
        join(a.address, &[("x-room", "r"), ("x-user", "u1")], None, None).await;
    first.quiet().await;
    drop(first);
    let (mut other, now) = join(
        b.address,
        &[("x-user", "u2")],
        session["token"].as_str(),
        None,
    )
    .await;
    assert_eq!(now["recovered"], false, "{now}");
    assert_ne!(now["id"], session["id"]);
    assert_eq!(other.me().await["rooms"], json!([]));
    drop(other);
    a.stop().await;
    b.stop().await;
}

/// WM5-d: a token works once: the second connection that presents it gets a new session.
#[tokio::test]
async fn wm5_d_a_token_works_once() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (first, session) = join(a.address, &[("x-room", "r")], None, None).await;
    drop(first);
    let (mut second, once) = join(
        b.address,
        &[],
        session["token"].as_str(),
        session["offset"].as_str(),
    )
    .await;
    assert_eq!(once["recovered"], true);
    let (mut third, twice) = join(b.address, &[], session["token"].as_str(), None).await;
    assert_eq!(twice["recovered"], false, "{twice}");
    assert_ne!(twice["id"], session["id"]);
    assert_eq!(third.me().await["rooms"], json!([]));
    assert_eq!(second.me().await["rooms"], json!(["r"]));
    drop((second, third));
    a.stop().await;
    b.stop().await;
}

/// WM5-m and WM5-n: a token presented with another cookie, or another `Authorization`, does not give the session of
/// its owner. The handshake credentials are what binds a session when the application sets no identity.
#[tokio::test]
async fn wm5_m_another_users_credentials() {
    for (name, mine, theirs) in [
        ("cookie", "sid=mine", "sid=theirs"),
        ("authorization", "Bearer mine", "Bearer theirs"),
    ] {
        let shared = Shared::new();
        let (a, b) = (
            Node::start(shared.recovering()).await,
            Node::start(shared.recovering()).await,
        );
        let (mut owner, session) =
            join(a.address, &[("x-room", "r"), (name, mine)], None, None).await;
        owner.quiet().await;
        drop(owner);
        let (mut thief, now) = join(
            b.address,
            &[(name, theirs)],
            session["token"].as_str(),
            None,
        )
        .await;
        assert_eq!(now["recovered"], false, "{name}: {now}");
        assert_ne!(now["id"], session["id"], "{name}");
        assert_eq!(thief.me().await["rooms"], json!([]), "{name}");
        drop(thief);
        a.stop().await;
        b.stop().await;
    }
}

/// WM5-p: two connections that present the same token at the same moment: exactly one recovers the session, the
/// other gets a new one, and an emission to the room reaches the first once.
#[tokio::test]
async fn wm5_p_one_token_two_connections_at_once() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (owner, session) = join(a.address, &[("x-room", "r")], None, None).await;
    drop(owner);
    let token = session["token"].as_str();
    let mut x = Client::open(a.address, &[]).await;
    let mut y = Client::open(b.address, &[]).await;
    x.hello(token, session["offset"].as_str()).await;
    y.hello(token, session["offset"].as_str()).await;
    let (sx, sy) = (x.session().await, y.session().await);
    let recovered: Vec<bool> = [&sx, &sy]
        .iter()
        .map(|s| s["recovered"].as_bool().unwrap())
        .collect();
    assert_eq!(recovered.iter().filter(|r| **r).count(), 1, "{sx} {sy}");
    let (winner, other) = if recovered[0] {
        (&mut x, &mut y)
    } else {
        (&mut y, &mut x)
    };
    a.server.to("r").emit("only", 1).await.unwrap();
    assert_eq!(winner.next().await["data"], 1);
    winner.quiet().await;
    other.quiet().await;
    drop((x, y));
    a.stop().await;
    b.stop().await;
}

/// WM5-q: a connection that is still open when another one takes its session over is closed with 1012
/// (`Session superseded`), and the new one is the only one that receives the events.
#[tokio::test]
async fn wm5_q_the_old_connection_is_superseded() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (mut old, session) = join(a.address, &[("x-room", "r")], None, None).await;
    let (mut new, now) = join(
        b.address,
        &[],
        session["token"].as_str(),
        session["offset"].as_str(),
    )
    .await;
    assert_eq!(now["recovered"], true, "{now}");
    assert_eq!(old.close_code().await, 1012);
    b.server.to("r").emit("only", 1).await.unwrap();
    assert_eq!(new.next().await["data"], 1);
    new.quiet().await;
    drop((old, new));
    a.stop().await;
    b.stop().await;
}

/// WM5-f: what was sent to a room before the client joined it is never replayed to it.
#[tokio::test]
async fn wm5_f_events_before_joining_are_not_replayed() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (mut client, session) = join(a.address, &[], None, None).await;
    b.server.to("r").emit("early", 1).await.unwrap();
    client.quiet().await;
    assert_eq!(client.ask("join", json!("r")).await, json!("joined"));
    b.server.to("r").emit("late", 2).await.unwrap();
    assert_eq!(client.next().await["data"], 2);
    drop(client);
    let (mut again, now) = join(
        b.address,
        &[],
        session["token"].as_str(),
        session["offset"].as_str(),
    )
    .await;
    assert_eq!(now["recovered"], true, "{now}");
    let frame = again.next().await;
    assert_eq!(frame["data"], 2, "only what came after the join: {frame}");
    again.quiet().await;
    drop(again);
    a.stop().await;
    b.stop().await;
}

/// WM2-e: a client that left a room on one node no longer receives what another node sends to it.
#[tokio::test]
async fn wm2_e_leaving_a_room() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.adapter()).await,
        Node::start(shared.adapter()).await,
    );
    let (mut stays, mut leaves) = (client_of(&a, "r", "").await, client_of(&a, "r", "").await);
    assert_eq!(leaves.ask("leave", json!("r")).await, json!("left"));
    b.server.to("r").emit("room", 1).await.unwrap();
    assert_eq!(stays.next().await["data"], 1);
    stays.quiet().await;
    leaves.quiet().await;
    drop((stays, leaves));
    a.stop().await;
    b.stop().await;
}

/// WM5-s: the answer to the hello carries an `offset`, so a page that has seen no logged frame can still
/// reconnect and get what it missed, each once.
#[tokio::test]
async fn wm5_s_the_session_offset_starts_the_replay() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (client, session) = join(a.address, &[("x-room", "r")], None, None).await;
    assert!(session["offset"].is_string(), "{session}");
    b.server.to("r").emit("missed", 1).await.unwrap();
    b.server.to("r").emit("missed", 2).await.unwrap();
    drop(client);
    let (mut again, now) = join(
        b.address,
        &[],
        session["token"].as_str(),
        session["offset"].as_str(),
    )
    .await;
    assert_eq!(now["recovered"], true, "{now}");
    for n in [1, 2] {
        assert_eq!(again.next().await["data"], n);
    }
    again.quiet().await;
    drop(again);
    a.stop().await;
    b.stop().await;
}

/// WM5-t: `client.close()` from the server forgets the session: the token of a client the server closed does not
/// bring it back to its rooms.
#[tokio::test]
async fn wm5_t_closing_a_client_forgets_its_session() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (mut client, session) = join(a.address, &[("x-room", "r")], None, None).await;
    client.send("bye", Value::Null).await;
    assert_eq!(client.close_code().await, 1000);
    let (mut again, now) = join(
        b.address,
        &[],
        session["token"].as_str(),
        session["offset"].as_str(),
    )
    .await;
    assert_eq!(now["recovered"], false, "{now}");
    assert_eq!(again.me().await["rooms"], json!([]));
    drop((client, again));
    a.stop().await;
    b.stop().await;
}

/// WM5-u: nothing reaches a client before its connection hook has accepted it: the first frame of a connection whose
/// hook waits is `pravel:session`, whatever was emitted meanwhile, and what comes later is not repeated.
#[tokio::test]
async fn wm5_u_nothing_before_the_hook_accepts() {
    let shared = Shared::new();
    let (a, hold) =
        Node::start_with::<HubModule, _>(shared.recovering(), |app| app.get::<Hold>()).await;
    let mut client = Client::open(a.address, &[("x-wait", "yes")]).await;
    client.hello(None, None).await;
    hold.gate.reached(1).await;
    a.server.broadcast("during", 1).await.unwrap();
    hold.gate.open(1);
    let session = client.session().await;
    assert_eq!(session["recovered"], false);
    a.server.broadcast("after", 2).await.unwrap();
    // The client was not there for `during`, so it may or may not be told; `after` ends the wait, and none repeats.
    let mut events = Vec::new();
    loop {
        let frame = client.next().await;
        let event = frame["event"].as_str().unwrap().to_owned();
        events.push(event.clone());
        if event == "after" {
            break;
        }
    }
    assert!(
        events == ["after"] || events == ["during", "after"],
        "{events:?}"
    );
    client.quiet().await;
    drop(client);
    a.stop().await;
}

/// WM6-a: with recovery off, frames are exactly `{"event","data"}`, with no `offset` and no session frame.
#[tokio::test]
async fn wm6_a_without_recovery_frames_are_plain() {
    let shared = Shared::new();
    let a = Node::start(shared.adapter()).await;
    let mut client = client_of(&a, "r", "").await;
    a.server
        .to("r")
        .emit("news", json!({ "n": 1 }))
        .await
        .unwrap();
    assert_eq!(
        client.next().await,
        json!({ "event": "news", "data": { "n": 1 } })
    );
    drop(client);
    a.stop().await;
}

/// WM6-b: replies, `client.emit` and the `exception` event have no offset and are not replayed.
#[tokio::test]
async fn wm6_b_replies_have_no_offset_and_are_not_replayed() {
    let shared = Shared::new();
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let (mut client, session) = join(a.address, &[("x-room", "r")], None, None).await;
    assert_eq!(client.ask("ping", Value::Null).await, json!("pong"));
    let own = client.ask("self", Value::Null).await;
    assert_eq!(own, json!({ "event": "self", "data": 1 }));
    let exception = client.ask("boom", Value::Null).await;
    assert_eq!(exception["event"], "exception");
    assert!(exception.get("offset").is_none(), "{exception}");
    b.server.to("r").emit("logged", 1).await.unwrap();
    let logged = client.next().await;
    assert!(logged["offset"].is_string(), "{logged}");
    b.server.to("r").emit("missed", 2).await.unwrap();
    // The client has seen `logged` and reconnects before it reads `missed`: only that one comes back, and none of
    // the replies and exceptions the client was sent.
    let (mut again, now) = rejoin(b.address, &[], &client, &session).await;
    assert_eq!(now["recovered"], true, "{now}");
    let replayed = again.next().await;
    assert_eq!(
        (replayed["event"].as_str(), &replayed["data"]),
        (Some("missed"), &json!(2))
    );
    again.quiet().await;
    drop((client, again));
    a.stop().await;
    b.stop().await;
}

/// WM7-a: a node that shuts down closes its connections with 1012 when recovery is on, so that a page reconnects at
/// once; WM7-b: with 1001 when it is off.
#[tokio::test]
async fn wm7_shutdown_close_codes() {
    let shared = Shared::new();
    let a = Node::start(shared.recovering()).await;
    let (mut client, _) = join(a.address, &[], None, None).await;
    a.stop.shutdown();
    assert_eq!(client.close_code().await, 1012);
    drop(client);
    within("listen returns", a.done).await.unwrap().unwrap();

    let b = Node::start(shared.adapter()).await;
    let mut plain = client_of(&b, "", "").await;
    b.stop.shutdown();
    assert_eq!(plain.close_code().await, 1001);
    drop(plain);
    within("listen returns", b.done).await.unwrap().unwrap();
}

/// What the clients of the rolling restart know of the nodes: the addresses that accept connections.
type Live = Arc<Mutex<Vec<SocketAddr>>>;

/// A page that follows the stream of `tick` events through reconnections, and returns the numbers it saw and how
/// many of its reconnections recovered the session. It stops when it has seen `last`. As the protocol of a page says,
/// it replaces its offset with the one of `pravel:session`: a connection may end before any frame with an offset.
async fn follow(
    live: Live,
    first: SocketAddr,
    last: i64,
    ready: tokio::sync::mpsc::UnboundedSender<()>,
) -> (Vec<i64>, usize, usize) {
    let (mut seen, mut recovered, mut fresh) = (Vec::new(), 0, 0);
    let mut state: Option<(String, Option<String>)> = None;
    let mut address = first;
    loop {
        let mut client = Client::open_or_wait(&live, address).await;
        let (token, offset) = state.clone().unzip();
        client
            .hello(token.as_deref(), offset.flatten().as_deref())
            .await;
        let Some(session) = client.try_session().await else {
            address = pick(&live);
            continue;
        };
        if state.is_none() {
            ready.send(()).unwrap();
        } else {
            if session["recovered"] == true {
                recovered += 1;
            } else {
                fresh += 1;
            }
        }
        client.offset = session["offset"].as_str().map(str::to_owned);
        state = session["token"]
            .as_str()
            .map(|t| (t.to_owned(), client.offset.clone()));
        while let Some(Frame::Text(text)) = client.frame().await {
            let frame: Value = serde_json::from_str(text.as_str()).unwrap();
            if let Some(offset) = frame["offset"].as_str() {
                client.offset = Some(offset.to_owned());
            }
            if frame["event"] == "tick" {
                let n = frame["data"].as_i64().unwrap();
                seen.push(n);
                if n == last {
                    return (seen, recovered, fresh);
                }
            }
            if let Some((_, offset)) = state.as_mut() {
                offset.clone_from(&client.offset);
            }
        }
        // The server closed the connection: go to a node that is up.
        address = pick(&live);
    }
}

/// Picks a node that is up.
fn pick(live: &Live) -> SocketAddr {
    loop {
        if let Some(address) = live.lock().unwrap().first().copied() {
            return address;
        }
    }
}

impl Client {
    /// Connects, going to a node that is up when this one refuses: a node may stop between the choice of its
    /// address and the connection.
    async fn open_or_wait(live: &Live, mut address: SocketAddr) -> Self {
        for _ in 0..200 {
            if let Ok((socket, _)) = connect_async(format!("ws://{address}/ws")).await {
                return Self {
                    socket,
                    offset: None,
                };
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            address = pick(live);
        }
        panic!("no node accepts connections");
    }

    /// Reads the answer to the hello, or `None` when the connection ended instead.
    async fn try_session(&mut self) -> Option<Value> {
        match self.frame().await {
            Some(Frame::Text(text)) => {
                let value: Value = serde_json::from_str(text.as_str()).unwrap();
                (value["event"] == "pravel:session").then(|| value["data"].clone())
            }
            _ => None,
        }
    }
}

/// A rolling restart: six pages follow a constant stream of events while the two nodes are stopped one after the
/// other and replaced. Every page sees every event once, in order, and every reconnection recovers its session.
#[tokio::test]
async fn wm5_r_a_rolling_restart_under_constant_emission() {
    const LAST: i64 = 300;
    let shared = Shared::new();
    let emitter = Node::start(shared.recovering()).await;
    let (a, b) = (
        Node::start(shared.recovering()).await,
        Node::start(shared.recovering()).await,
    );
    let live: Live = Arc::new(Mutex::new(vec![a.address, b.address]));
    let (ready, mut started) = tokio::sync::mpsc::unbounded_channel();
    let pages: Vec<_> = (0..6)
        .map(|i| {
            let first = if i % 2 == 0 { a.address } else { b.address };
            tokio::spawn(follow(live.clone(), first, LAST, ready.clone()))
        })
        .collect();
    // Emission starts when every page has its session.
    for _ in 0..6 {
        within("a page starts", started.recv()).await.unwrap();
    }
    let stream = {
        let server = emitter.server.clone();
        tokio::spawn(async move {
            for n in 0..=LAST {
                server.broadcast("tick", n).await.unwrap();
                tokio::time::sleep(Duration::from_millis(3)).await;
            }
        })
    };
    // Replace A, then B, while the events keep coming.
    live.lock().unwrap().retain(|address| *address != a.address);
    a.stop().await;
    let a2 = Node::start(shared.recovering()).await;
    live.lock().unwrap().push(a2.address);
    live.lock().unwrap().retain(|address| *address != b.address);
    b.stop().await;
    let b2 = Node::start(shared.recovering()).await;
    live.lock().unwrap().push(b2.address);
    within("the stream ends", stream).await.unwrap();
    let expected: Vec<i64> = (0..=LAST).collect();
    for page in pages {
        let (seen, recovered, fresh) = within("a page finishes", page).await.unwrap();
        assert_eq!(seen, expected);
        assert!(recovered >= 1, "a page was moved at least once");
        assert_eq!(fresh, 0, "every reconnection recovered its session");
    }
    a2.stop().await;
    b2.stop().await;
    emitter.stop().await;
}

/// WM9: a gateway written with the builders of the crate on one node, and the one of the macros on the other, give
/// the same result for a room that spans both.
mod by_hand {
    use pravel::{Controller, ControllerBuilder, Injectable};
    use pravel_websockets::{connected_socket, on_connection};

    use super::*;

    /// Root module.
    #[module(imports = [WebSocketModule], controllers = [Room], exports = [WsServer])]
    pub struct Root;

    /// A gateway that puts every client in the room `r`.
    pub struct Room;

    impl Injectable for Room {
        type Dependencies = ();

        /// Creates the gateway. Never fails.
        async fn inject((): ()) -> Result<Self> {
            Ok(Self)
        }
    }

    impl Controller for Room {
        type Injectables = ();

        /// Declares the connection hook.
        fn routes((): ()) -> ControllerBuilder<Self> {
            ControllerBuilder::new("").route(
                on_connection()
                    .params((connected_socket(),))
                    .handler(Self::on_connect),
            )
        }
    }

    impl Room {
        /// Joins the room `r`.
        async fn on_connect(self: Arc<Self>, client: WsClient) -> Result<()> {
            client.join("r");
            Ok(())
        }
    }
}

/// WM9: a room that spans a node written by hand and a node written with the macro receives the same events.
#[tokio::test]
async fn wm9_by_hand_and_with_macros_share_a_room() {
    let shared = Shared::new();
    let a = Node::start(shared.adapter()).await;
    let (b, ()) = Node::start_with::<by_hand::Root, ()>(shared.adapter(), |_| ()).await;
    let mut on_a = client_of(&a, "r", "").await;
    let mut on_b = Client::open(b.address, &[]).await;
    within("listed", async {
        while b.server.local_room("r").is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    a.server.to("r").emit("hello", 1).await.unwrap();
    b.server.to("r").emit("hello", 2).await.unwrap();
    for client in [&mut on_a, &mut on_b] {
        let mut got = [
            client.next().await["data"].clone(),
            client.next().await["data"].clone(),
        ];
        got.sort_by_key(ToString::to_string);
        assert_eq!(got, [json!(1), json!(2)]);
    }
    drop((on_a, on_b));
    a.stop().await;
    b.stop().await;
}

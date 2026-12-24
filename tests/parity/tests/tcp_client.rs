//! The TCP client against raw sockets and real services: rules WF1, CL7 and CL8.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/microservices/client/client-tcp.ts`,
//! `client/client-proxy.ts` and `helpers/json-socket.ts`. `ClientsModule` has no counterpart: a client is a provider.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
};

use pravel::prelude::*;
use pravel_parity::*;
use serde_json::{Value as Json, json};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

/// A raw listener on a port chosen by the system.
async fn listener() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// Accepts one connection on `listener`.
async fn accept(listener: &TcpListener) -> Raw {
    let (stream, _) = within("accept", listener.accept()).await.unwrap();
    Raw::from_stream(stream)
}

/// WF1: what the client writes is a frame whose prefix is the UTF-16 length of the packet, with the pattern as
/// given, and it reads the frames NestJS writes, with the keys in NestJS's order: a response and an error.
#[tokio::test]
async fn wf1_a_client_frames() {
    let (listener, port) = listener().await;
    let client = ClientProxy::<Peer>::new(TcpClient::new("127.0.0.1", port));
    let service = async {
        let mut raw = accept(&listener).await;
        let mut sent = Vec::new();
        for answer in [
            |id: &str| format!(r#"{{"response":3,"isDisposed":true,"id":"{id}"}}"#),
            |id: &str| {
                format!(
                    r#"{{"err":{{"status":"error","message":"x"}},"isDisposed":true,"id":"{id}"}}"#
                )
            },
        ] {
            let frame = raw.read_wire().await;
            assert_eq!(frame.prefix, utf16_len(&frame.text).to_string());
            let packet = frame.json();
            let id = packet["id"].as_str().unwrap().to_owned();
            let text = answer(&id);
            raw.write(format!("{}#{text}", utf16_len(&text))).await;
            sent.push(packet);
        }
        sent
    };
    let calls = async {
        let first = client
            .send::<i64>(json!({ "cmd": "sum" }), json!([1, 2]))
            .await;
        let second = client.send::<i64>("other", json!("é")).await;
        (first, second)
    };
    let (sent, (first, second)) = tokio::join!(service, calls);
    assert_eq!(first.unwrap(), 3);
    match second {
        Err(ClientError::Remote(error)) => assert_eq!(error.to_string(), "x"),
        other => panic!("{other:?}"),
    }
    assert_eq!(sent[0]["pattern"], json!({ "cmd": "sum" }));
    assert_eq!(sent[0]["data"], json!([1, 2]));
    assert_eq!(sent[1]["pattern"], "other");
    assert_eq!(sent[1]["data"], "é");
    assert_ne!(
        sent[0]["id"], sent[1]["id"],
        "every request has an id of its own"
    );
    client.close().await;
}

/// Port of the backend of [`by_hand`], set by its test.
static HAND_PORT: AtomicU16 = AtomicU16::new(0);

/// Port of the backend of [`with_macros`], set by its test.
static MACRO_PORT: AtomicU16 = AtomicU16::new(0);

/// Starts a backend that answers one request with "pong", then waits for the connection to close and records
/// `backend closed`.
async fn backend() -> (u16, JoinHandle<()>) {
    let (listener, port) = listener().await;
    let task = tokio::spawn(async move {
        let mut raw = accept(&listener).await;
        let id = raw.read_packet().await["id"].clone();
        raw.send(&json!({ "id": id, "response": "pong", "isDisposed": true }))
            .await;
        raw.expect_closed().await;
        record("backend closed");
    });
    (port, task)
}

/// CL7: a handler that is still running when shutdown begins can use the client of its module to the end, and the
/// client closes its connection afterwards, in `on_application_shutdown`.
async fn client_closes_after_the_drain<M: Module + Export<Gate>>(port: &AtomicU16) {
    start_journal();
    let (backend_port, backend) = backend().await;
    port.store(backend_port, Ordering::SeqCst);
    let (listener, _) = listener().await;
    let address = listener.local_addr().unwrap();
    let service = Factory::create_microservice::<M>(TcpServer::from_listener(listener))
        .await
        .unwrap();
    let (gate, handle) = (service.get::<Gate>(), service.shutdown_handle());
    let serving = tokio::spawn(service.listen());

    let mut raw = Raw::connect(address).await;
    raw.send(&request(json!("relay"), Json::Null)).await;
    gate.reached(1).await;
    handle.shutdown();
    let refused = async { while TcpStream::connect(address).await.is_ok() {} };
    within("the server stops accepting", refused).await;
    gate.open(1);
    assert_eq!(raw.read_packet().await, response(json!("pong")));
    within("listen returns", serving).await.unwrap().unwrap();
    within("the backend sees the close", backend).await.unwrap();
    assert_eq!(take_journal(), ["handler answered", "backend closed"]);
}

/// The module and the controller written by hand.
mod by_hand {
    use super::*;

    /// Controller that relays a request to the backend.
    pub struct Relay {
        math: Arc<ClientProxy<Peer>>,
        gate: Arc<Gate>,
    }

    impl Relay {
        /// Waits at the gate, asks the backend and answers with its response.
        async fn relay(self: Arc<Self>) -> Result<Json> {
            self.gate.pass().await;
            let value: Json = self.math.send("ping", Json::Null).await?;
            record("handler answered");
            Ok(value)
        }
    }

    impl Controller for Relay {
        type Injectables = ();

        /// Declares the message `relay`.
        fn routes((): ()) -> ControllerBuilder<Self> {
            ControllerBuilder::new("").route(message_pattern("relay").handler(Self::relay))
        }
    }

    /// Owns the client, the gate and the controller.
    pub struct Hand {
        math: Arc<ClientProxy<Peer>>,
        gate: Arc<Gate>,
        controller: Arc<Relay>,
    }

    impl Module for Hand {
        type Imports = ();

        /// Creates the client, which connects on first use.
        async fn create((): ()) -> Result<Self> {
            let port = HAND_PORT.load(Ordering::SeqCst);
            let math = Arc::new(ClientProxy::new(TcpClient::new("127.0.0.1", port)));
            let gate = Arc::new(Gate::default());
            let controller = Arc::new(Relay {
                math: math.clone(),
                gate: gate.clone(),
            });
            Ok(Self {
                math,
                gate,
                controller,
            })
        }

        /// Declares the controller, and closes the client on shutdown.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module
                .controller(&self.controller, ())
                .on_application_shutdown(&self.math);
        }
    }

    impl Export<Gate> for Hand {
        /// Gives the test the gate.
        fn export(&self) -> Arc<Gate> {
            self.gate.clone()
        }
    }
}

/// CL7-a: with a hand-written module, which registers the shutdown hook itself.
#[tokio::test]
async fn cl7_a_client_closes_after_the_drain_by_hand() {
    client_closes_after_the_drain::<by_hand::Hand>(&HAND_PORT).await;
}

/// The same module written with macros.
mod with_macros {
    use super::*;

    /// Controller that relays a request to the backend.
    #[injectable]
    pub struct Relay {
        math: Arc<ClientProxy<Peer>>,
        gate: Arc<Gate>,
    }

    #[controller]
    impl Relay {
        /// Waits at the gate, asks the backend and answers with its response.
        #[message_pattern("relay")]
        async fn relay(&self) -> Result<Json> {
            self.gate.pass().await;
            let value: Json = self.math.send("ping", Json::Null).await?;
            record("handler answered");
            Ok(value)
        }
    }

    /// Owns the client; `#[module]` finds its shutdown hook.
    #[module(
        controllers = [Relay],
        providers = [
            { provide: Gate, use_value: Gate::default() },
            { provide: ClientProxy<Peer>, use_value: ClientProxy::new(TcpClient::new("127.0.0.1", MACRO_PORT.load(Ordering::SeqCst))) },
        ],
        exports = [Gate],
    )]
    pub struct Macro;
}

/// CL7-a: with `#[module]`, which finds the shutdown hook of the client by itself.
#[tokio::test]
async fn cl7_a_client_closes_after_the_drain_with_module_macro() {
    client_closes_after_the_drain::<with_macros::Macro>(&MACRO_PORT).await;
}

/// Name of the first service of CL8.
pub enum Users {}

/// Name of the second service of CL8.
pub enum Orders {}

/// Starts a service whose message `who` answers with `name`.
async fn named_service(name: &'static str) -> Service {
    let who = message_pattern("who")
        .handler(move |_: Arc<TestController>| async move { Ok::<_, Exception>(name) });
    serve_routes(ControllerBuilder::new("").route(who)).await
}

/// Port of the first service for the module written by hand.
static USERS_PORT: AtomicU16 = AtomicU16::new(0);
/// Port of the second service for the module written by hand.
static ORDERS_PORT: AtomicU16 = AtomicU16::new(0);
/// Port of the first service for the module written with macros.
static MACRO_USERS_PORT: AtomicU16 = AtomicU16::new(0);
/// Port of the second service for the module written with macros.
static MACRO_ORDERS_PORT: AtomicU16 = AtomicU16::new(0);

/// Asks the gateway for `both` and returns the answer. Both clients of its module were injected by type.
async fn ask_both<M: Module>(users_port: &AtomicU16, orders_port: &AtomicU16) -> Json {
    let (users, orders) = (named_service("users").await, named_service("orders").await);
    users_port.store(users.address.port(), Ordering::SeqCst);
    orders_port.store(orders.address.port(), Ordering::SeqCst);
    let (listener, _) = listener().await;
    let address: SocketAddr = listener.local_addr().unwrap();
    let gateway = Factory::create_microservice::<M>(TcpServer::from_listener(listener))
        .await
        .unwrap();
    let handle = gateway.shutdown_handle();
    let serving = tokio::spawn(gateway.listen());
    let mut raw = Raw::connect(address).await;
    raw.send(&request(json!("both"), Json::Null)).await;
    let answer = raw.read_packet().await;
    handle.shutdown();
    within("listen returns", serving).await.unwrap().unwrap();
    users.stop().await.unwrap();
    orders.stop().await.unwrap();
    answer
}

/// Controller of CL8 written by hand: it asks each service through its own client.
struct BothByHand {
    users: Arc<ClientProxy<Users>>,
    orders: Arc<ClientProxy<Orders>>,
}

impl BothByHand {
    /// Returns what both services answer to `who`, in this order.
    async fn both(self: Arc<Self>) -> Result<[String; 2]> {
        Ok([
            self.users.send("who", Json::Null).await?,
            self.orders.send("who", Json::Null).await?,
        ])
    }
}

impl Controller for BothByHand {
    type Injectables = ();

    /// Declares the message `both`.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("").route(message_pattern("both").handler(Self::both))
    }
}

/// Module of CL8 written by hand, with two clients that only their type tells apart.
struct TwoClients {
    users: Arc<ClientProxy<Users>>,
    orders: Arc<ClientProxy<Orders>>,
    controller: Arc<BothByHand>,
}

impl Module for TwoClients {
    type Imports = ();

    /// Creates both clients and the controller that receives them.
    async fn create((): ()) -> Result<Self> {
        let users = Arc::new(ClientProxy::new(TcpClient::new(
            "127.0.0.1",
            USERS_PORT.load(Ordering::SeqCst),
        )));
        let orders = Arc::new(ClientProxy::new(TcpClient::new(
            "127.0.0.1",
            ORDERS_PORT.load(Ordering::SeqCst),
        )));
        let controller = Arc::new(BothByHand {
            users: users.clone(),
            orders: orders.clone(),
        });
        Ok(Self {
            users,
            orders,
            controller,
        })
    }

    /// Declares the controller and closes both clients on shutdown.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module
            .controller(&self.controller, ())
            .on_application_shutdown(&self.users)
            .on_application_shutdown(&self.orders);
    }
}

/// CL8-a: with the clients created by hand, the ones the controller uses are the ones named by type.
#[tokio::test]
async fn cl8_a_two_clients_by_hand() {
    assert_eq!(
        ask_both::<TwoClients>(&USERS_PORT, &ORDERS_PORT).await,
        response(json!(["users", "orders"]))
    );
}

/// The same gateway written with macros.
mod two_clients_with_macros {
    use super::*;

    /// Controller of CL8 that asks each service through its own client.
    #[injectable]
    pub struct Both {
        users: Arc<ClientProxy<Users>>,
        orders: Arc<ClientProxy<Orders>>,
    }

    #[controller]
    impl Both {
        /// Returns what both services answer to `who`, in this order.
        #[message_pattern("both")]
        async fn both(&self) -> Result<[String; 2]> {
            Ok([
                self.users.send("who", Json::Null).await?,
                self.orders.send("who", Json::Null).await?,
            ])
        }
    }

    /// Module with two clients that only their type tells apart.
    #[module(
        controllers = [Both],
        providers = [
            { provide: ClientProxy<Users>, use_value: ClientProxy::new(TcpClient::new("127.0.0.1", MACRO_USERS_PORT.load(Ordering::SeqCst))) },
            { provide: ClientProxy<Orders>, use_value: ClientProxy::new(TcpClient::new("127.0.0.1", MACRO_ORDERS_PORT.load(Ordering::SeqCst))) },
        ],
    )]
    pub struct Gateway;
}

/// CL8-a: with `#[module]`, each client reaches its own service.
#[tokio::test]
async fn cl8_a_two_clients_with_module_macro() {
    let answer =
        ask_both::<two_clients_with_macros::Gateway>(&MACRO_USERS_PORT, &MACRO_ORDERS_PORT).await;
    assert_eq!(answer, response(json!(["users", "orders"])));
}

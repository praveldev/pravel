//! Services of messages, and raw TCP connections that speak the wire format of NestJS without pravel's codec.
//!
//! A raw connection writes and reads bytes itself, so an error in the codec of pravel cannot cancel itself out.

use std::{net::SocketAddr, sync::Arc};

use pravel::{AppError, Microservice, ShutdownHandle, prelude::*};
use serde_json::Value as Json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

use crate::{Node, Setup, TestController, create_with, within};

/// Names the service of the tests, for [`ClientProxy`].
pub enum Peer {}

/// Counts the UTF-16 code units of a text: the length of a frame (rule WF2).
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Writes a packet as a frame: its length in UTF-16 units, `#`, and the JSON text.
pub fn frame(packet: &Json) -> Vec<u8> {
    let text = packet.to_string();
    format!("{}#{text}", utf16_len(&text)).into_bytes()
}

/// Builds the request packet of NestJS, with the id `x1`.
pub fn request(pattern: Json, data: Json) -> Json {
    serde_json::json!({ "pattern": pattern, "data": data, "id": "x1" })
}

/// Builds the packet of a successful answer to [`request`].
pub fn response(value: Json) -> Json {
    serde_json::json!({ "id": "x1", "response": value, "isDisposed": true })
}

/// Builds the packet of a failed answer to [`request`].
pub fn failure(err: Json) -> Json {
    serde_json::json!({ "id": "x1", "err": err, "isDisposed": true })
}

/// Builds the packet of the error the caller gets for every exception that is not an `RpcException` (rule RX2).
pub fn internal_error() -> Json {
    failure(serde_json::json!({ "status": "error", "message": "Internal server error" }))
}

/// A frame read from a connection.
#[derive(Debug)]
pub struct Frame {
    /// The announced length, as written.
    pub prefix: String,
    /// The JSON text.
    pub text: String,
}

impl Frame {
    /// Returns the frame as it travelled: prefix, `#` and text.
    pub fn wire(&self) -> String {
        format!("{}#{}", self.prefix, self.text)
    }

    /// Parses the text. Key order does not matter in comparisons.
    pub fn json(&self) -> Json {
        serde_json::from_str(&self.text).unwrap_or_else(|error| panic!("{error}: {:?}", self.text))
    }
}

/// A plain TCP connection to a service, with a buffer for what was read ahead.
pub struct Raw {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Raw {
    /// Opens a connection.
    pub async fn connect(address: SocketAddr) -> Self {
        let stream = within("raw connect", TcpStream::connect(address)).await;
        Self {
            stream: stream.unwrap(),
            buffer: Vec::new(),
        }
    }

    /// Wraps a connection that was accepted, for tests that play the other side of a client.
    pub fn from_stream(stream: TcpStream) -> Self {
        Self {
            stream,
            buffer: Vec::new(),
        }
    }

    /// Writes bytes as they are.
    pub async fn write(&mut self, bytes: impl AsRef<[u8]>) {
        let written = self.stream.write_all(bytes.as_ref()).await;
        written.unwrap_or_else(|error| panic!("write failed: {error}"));
    }

    /// Writes a packet as one frame.
    pub async fn send(&mut self, packet: &Json) {
        self.write(frame(packet)).await;
    }

    /// Reads more bytes into the buffer. Returns `false` when the peer closed the connection or reset it.
    async fn fill(&mut self) -> bool {
        let mut chunk = [0_u8; 4096];
        let read = within("raw read", self.stream.read(&mut chunk)).await;
        match read {
            Ok(0) | Err(_) => false,
            Ok(count) => {
                self.buffer
                    .extend_from_slice(chunk.get(..count).unwrap_or_default());
                true
            }
        }
    }

    /// Reads one frame. Returns `None` when the connection ended before the frame was complete; panics when the
    /// length does not match the text, which means that pravel wrote a wrong prefix.
    pub async fn read_frame(&mut self) -> Option<Frame> {
        loop {
            if let Some((frame, used)) = self.parse() {
                self.buffer.drain(..used);
                return Some(frame);
            }
            if !self.fill().await {
                return None;
            }
        }
    }

    /// Finds one complete frame at the start of the buffer. Returns it with the number of bytes it used.
    fn parse(&self) -> Option<(Frame, usize)> {
        let hash = self.buffer.iter().position(|byte| *byte == b'#')?;
        let prefix = std::str::from_utf8(self.buffer.get(..hash)?).ok()?;
        let length: usize = prefix
            .parse()
            .unwrap_or_else(|_| panic!("prefix is not a number: {prefix:?}"));
        let rest = self.buffer.get(hash + 1..)?;
        let valid = match std::str::from_utf8(rest) {
            Ok(text) => text,
            Err(error) => std::str::from_utf8(rest.get(..error.valid_up_to())?).ok()?,
        };
        let mut units = 0;
        for (index, character) in valid.char_indices() {
            if units == length {
                let text = valid.get(..index)?.to_owned();
                return Some((
                    Frame {
                        prefix: prefix.to_owned(),
                        text,
                    },
                    hash + 1 + index,
                ));
            }
            units += character.len_utf16();
            assert!(
                units <= length,
                "the prefix {length} ends inside a character of {valid:?}"
            );
        }
        (units == length).then(|| {
            (
                Frame {
                    prefix: prefix.to_owned(),
                    text: valid.to_owned(),
                },
                hash + 1 + valid.len(),
            )
        })
    }

    /// Reads one frame and returns its JSON. Panics when the connection ended first.
    pub async fn read_packet(&mut self) -> Json {
        match self.read_frame().await {
            Some(frame) => frame.json(),
            None => panic!("the connection ended before an answer"),
        }
    }

    /// Reads one frame and returns it. Panics when the connection ended first.
    pub async fn read_wire(&mut self) -> Frame {
        match self.read_frame().await {
            Some(frame) => frame,
            None => panic!("the connection ended before an answer"),
        }
    }

    /// Waits until the peer closes the connection. Panics when it sends anything first.
    pub async fn expect_closed(&mut self) {
        if !self.buffer.is_empty() {
            panic!(
                "expected the connection to close, but there are bytes: {:?}",
                self.buffer
            );
        }
        if self.fill().await {
            panic!(
                "expected the connection to close, but got {:?}",
                self.buffer
            );
        }
    }

    /// Waits until the peer closes the connection and returns the frames it sent before.
    pub async fn read_until_closed(&mut self) -> Vec<Json> {
        let mut packets = Vec::new();
        while let Some(frame) = self.read_frame().await {
            packets.push(frame.json());
        }
        packets
    }
}

/// A microservice serving on a port chosen by the system.
pub struct Service {
    /// Where the service listens.
    pub address: SocketAddr,
    /// Asks the service to stop.
    pub handle: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

impl Service {
    /// Opens a raw connection.
    pub async fn raw(&self) -> Raw {
        Raw::connect(self.address).await
    }

    /// Creates a client of this service.
    pub fn client(&self) -> ClientProxy<Peer> {
        ClientProxy::new(TcpClient::new("127.0.0.1", self.address.port()))
    }

    /// Sends one request on a new raw connection and returns the answer packet.
    pub async fn ask(&self, pattern: Json, data: Json) -> Json {
        let mut raw = self.raw().await;
        raw.send(&request(pattern, data)).await;
        raw.read_packet().await
    }

    /// Stops the service and returns what `listen` returned.
    pub async fn stop(self) -> Result<(), AppError> {
        self.handle.shutdown();
        within("service stops", self.task).await.unwrap()
    }
}

/// The module that holds the routes of a test: one controller on the module `R`.
pub fn routes_setup(routes: ControllerBuilder<TestController>) -> Setup {
    let mut routes = Some(routes);
    Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes);
        }
    })
}

/// Starts a microservice with the routes of a test and the default limits of the server.
pub async fn serve_routes(routes: ControllerBuilder<TestController>) -> Service {
    start_service(routes_setup(routes), |server| server, |_| {}).await
}

/// Starts a microservice. `tune_server` sets the limits of the server and `tune_app` the global components and
/// the shutdown. Returns when the server accepts connections.
pub async fn start_service(
    setup: Setup,
    tune_server: impl FnOnce(TcpServer) -> TcpServer,
    tune_app: impl FnOnce(&mut Microservice<Node<'R'>>),
) -> Service {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tune_server(TcpServer::from_listener(listener));
    let mut service = create_with(setup, Factory::create_microservice::<Node<'R'>>(server))
        .await
        .unwrap();
    tune_app(&mut service);
    let handle = service.shutdown_handle();
    let task = tokio::spawn(service.listen());
    Service {
        address,
        handle,
        task,
    }
}

/// Sends `GET <path>` to an HTTP server on a new connection and returns the status code and the body.
pub async fn http_get(address: SocketAddr, path: &str) -> (u16, String) {
    let (status, rest) = within("http get", crate::get_over_tcp(address, path)).await;
    let code = status
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok());
    let body = rest
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or_default();
    (code.unwrap_or_default(), body.to_owned())
}

/// A hybrid application: HTTP and messages served by one process.
pub struct Hybrid {
    /// Where the HTTP server listens.
    pub http: SocketAddr,
    /// Where the connected microservice listens.
    pub messages: SocketAddr,
    /// Asks the application to stop.
    pub handle: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

impl Hybrid {
    /// Opens a raw connection to the microservice.
    pub async fn raw(&self) -> Raw {
        Raw::connect(self.messages).await
    }

    /// Creates a client of the microservice.
    pub fn client(&self) -> ClientProxy<Peer> {
        ClientProxy::new(TcpClient::new("127.0.0.1", self.messages.port()))
    }

    /// Sends one request on a new raw connection and returns the answer packet.
    pub async fn ask(&self, pattern: Json, data: Json) -> Json {
        let mut raw = self.raw().await;
        raw.send(&request(pattern, data)).await;
        raw.read_packet().await
    }

    /// Sends `GET <path>` to the HTTP server and returns the status and the body.
    pub async fn get(&self, path: &str) -> (u16, String) {
        http_get(self.http, path).await
    }

    /// Stops the application and returns what `listen` returned.
    pub async fn stop(self) -> Result<(), AppError> {
        self.handle.shutdown();
        within("hybrid stops", self.task).await.unwrap()
    }

    /// Waits until `listen` returns by itself and returns its result.
    pub async fn finished(self) -> Result<(), AppError> {
        within("hybrid ends", self.task).await.unwrap()
    }
}

/// Starts a hybrid application on ports chosen by the system. `tune` receives the application and the
/// TCP server of the messages, and connects the server in the way the test needs.
pub async fn start_hybrid<M: Module>(
    setup: Setup,
    tune: impl FnOnce(&mut App<M, AxumAdapter>, TcpServer),
) -> Hybrid {
    let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let messages = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (http_address, messages_address) =
        (http.local_addr().unwrap(), messages.local_addr().unwrap());
    let mut app = create_with(setup, Factory::create::<M>()).await.unwrap();
    tune(&mut app, TcpServer::from_listener(messages));
    let handle = app.shutdown_handle();
    let task = tokio::spawn(app.listen(http));
    Hybrid {
        http: http_address,
        messages: messages_address,
        handle,
        task,
    }
}

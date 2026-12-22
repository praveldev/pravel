//! The client side of the TCP transport (`ClientTCP`).
//!
//! # State of a client
//!
//! A [`TcpClient`] is in one of three states, kept behind a `std::sync::Mutex` that is never held across an `await`:
//!
//! - **Idle**: no connection. The first `connect`, `send` or `emit` starts an attempt.
//! - **Connecting**: an attempt runs in a task of its own. Callers share it, failure included, and one that gives up
//!   does not end it (rule CL1). `close` and dropping the client abort it at once; its callers then fail with `Closed`
//!   (rule CL6). The task holds the shared state, not the client, and the client aborts it when dropped, so no task
//!   outlives a dropped client.
//! - **Open**: one task runs the connection (see `run_connection`). When it ends, every pending request fails with
//!   `Closed`, and the next call replaces the state by a new attempt.
//!
//! Closing a connection (by `close`, or because the client was dropped) writes what is queued, shuts down the writing
//! side so that the service sees the end, and reads and discards for one second at most until the service closes: a
//! socket closed with unread input resets the connection, and the service may lose what it has not read yet.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use pravel_common::{BoxFuture, Value};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};

use super::{
    DEFAULT_MAX_MESSAGE_SIZE,
    frame::{
        FrameReader, LINGER, WriteError, discard_until_closed, encode_frame, write_all_steady,
    },
};
use crate::{ClientError, ClientTransport, Pattern, RequestPacket, ResponsePacket, router::shown};

/// How many frames wait for the writer of a connection. A caller that finds it full waits.
const REQUEST_QUEUE: usize = 64;

/// How long `close` waits for the queued frames to be written and the writing side to be shut down (rule CL6).
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Opens a connection to the service. Replaced in tests, to control when and whether it succeeds.
type Connector = Box<dyn Fn() -> BoxFuture<'static, io::Result<TcpStream>> + Send + Sync>;

/// Sends messages over TCP, compatible with NestJS's `Transport.TCP`.
pub struct TcpClient {
    max_message_size: usize,
    next_id: AtomicU64,
    connector: Connector,
    shared: Arc<Shared>,
}

impl TcpClient {
    /// Creates a client for a host name or address, and a port. Does not connect.
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        let host: String = host.into();
        let connector: Connector = Box::new(move || {
            let host = host.clone();
            Box::pin(async move {
                let stream = TcpStream::connect((host.as_str(), port)).await?;
                if let Err(error) = stream.set_nodelay(true) {
                    tracing::debug!("cannot set TCP_NODELAY: {error}");
                }
                Ok(stream)
            })
        });
        Self {
            max_message_size: DEFAULT_MAX_MESSAGE_SIZE,
            next_id: AtomicU64::new(0),
            connector,
            shared: Arc::new(Shared {
                state: Mutex::new(State::Idle),
                attempts: AtomicU64::new(0),
            }),
        }
    }

    /// Sets the maximum size of a message in bytes, in both directions. The default is 16 MiB.
    pub fn max_message_size(mut self, bytes: usize) -> Self {
        self.max_message_size = bytes;
        self
    }

    /// Replaces the way a connection is opened.
    #[cfg(test)]
    fn with_connector(mut self, connector: Connector) -> Self {
        self.connector = connector;
        self
    }

    /// Returns the open connection, opening one first when there is none. Fails with `Connect`, or with `Closed` when
    /// `close` abandoned the attempt.
    ///
    /// Cancel safe: a caller that is dropped leaves the attempt running for the others.
    async fn open(&self) -> Result<Arc<Connection>, ClientError> {
        let mut attempt = match self.join_or_start() {
            Ok(connection) => return Ok(connection),
            Err(attempt) => attempt,
        };
        // An error means that the task was aborted before it finished: by `close`, or by dropping the client.
        let finished = attempt
            .wait_for(Option::is_some)
            .await
            .map(|outcome| outcome.clone());
        match finished {
            Ok(Some(Ok(connection))) => Ok(connection),
            Ok(Some(Err(failure))) => Err(failure.into_error()),
            Ok(None) | Err(_) => Err(ClientError::Closed),
        }
    }

    /// Returns the open connection, or the attempt to wait for: the one that runs, or a new one.
    fn join_or_start(&self) -> Result<Arc<Connection>, watch::Receiver<Option<Attempted>>> {
        let mut state = self.shared.lock();
        match &*state {
            State::Open(live) if live.connection.is_open() => {
                return Ok(Arc::clone(&live.connection));
            }
            // An attempt whose task is gone without a result (its runtime ended, or it panicked) is not joined.
            State::Connecting(attempt) if attempt.outcome.has_changed().is_ok() => {
                return Err(attempt.outcome.clone());
            }
            State::Idle | State::Open(_) | State::Connecting(_) => {}
        }
        let id = self.shared.attempts.fetch_add(1, Ordering::Relaxed);
        let (finished, outcome) = watch::channel(None);
        let task = tokio::spawn(run_attempt(
            Arc::clone(&self.shared),
            id,
            (self.connector)(),
            self.max_message_size,
            finished,
        ));
        *state = State::Connecting(Attempt {
            id,
            outcome: outcome.clone(),
            task,
        });
        Err(outcome)
    }

    /// Counts the requests of the open connection that wait for a response.
    #[cfg(test)]
    async fn pending_len(&self) -> usize {
        match &*self.shared.lock() {
            State::Open(live) => live.connection.pending.len(),
            State::Idle | State::Connecting(_) => 0,
        }
    }

    /// Writes a packet as a frame. Fails with `Encode` when it is above the limit.
    fn frame_of(&self, packet: &RequestPacket) -> Result<Vec<u8>, ClientError> {
        let text = packet
            .to_text()
            .map_err(|error| ClientError::Encode(Box::new(error)))?;
        encode_frame(&text, self.max_message_size)
            .map_err(|error| ClientError::Encode(Box::new(error)))
    }

    /// Queues a frame on the connection, and registers the request `id` first when there is one. When the connection
    /// turns out to have ended before the frame was queued, nothing was sent, so it connects again once (rule CL4).
    async fn submit(
        &self,
        frame: Vec<u8>,
        id: Option<String>,
    ) -> Result<Option<PendingCall>, ClientError> {
        let mut again = true;
        loop {
            let connection = self.open().await?;
            let call = match &id {
                Some(id) => match connection.pending.register(id.clone()) {
                    Some(call) => Some(call),
                    None if again && !*connection.closing.borrow() => {
                        again = false;
                        continue;
                    }
                    None => return Err(ClientError::Closed),
                },
                None => None,
            };
            // Waits for room in the queue, unless `close` comes first: a caller that waited must not reconnect then.
            let mut closing = connection.closing.subscribe();
            let reserved = tokio::select! {
                biased;
                _ = closing.wait_for(|requested| *requested) => return Err(ClientError::Closed),
                reserved = connection.frames.reserve() => reserved,
            };
            match reserved {
                Ok(permit) => {
                    permit.send(frame);
                    return Ok(call);
                }
                Err(_) if again && !*connection.closing.borrow() => again = false,
                Err(_) => return Err(ClientError::Closed),
            }
        }
    }
}

impl Drop for TcpClient {
    /// Aborts an attempt to connect, so that no task outlives the client. An open connection ends by itself once its
    /// queue has no sender left: it writes what is queued and closes.
    fn drop(&mut self) {
        let previous = std::mem::replace(&mut *self.shared.lock(), State::Idle);
        if let State::Connecting(attempt) = previous {
            attempt.task.abort();
        }
    }
}

impl ClientTransport for TcpClient {
    /// Opens the connection unless it is open.
    async fn connect(&self) -> Result<(), ClientError> {
        self.open().await.map(drop)
    }

    /// Writes the request, then waits for the first packet with its id (rules CL2 and CL3).
    async fn send(&self, pattern: Pattern, data: Value) -> Result<Value, ClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed).to_string();
        let packet =
            RequestPacket::request(pattern.value().clone(), data, Value::String(id.clone()));
        // Before connecting: a request that cannot be sent opens nothing.
        let frame = self.frame_of(&packet)?;
        match self.submit(frame, Some(id)).await? {
            Some(mut call) => call.response().await,
            None => Err(ClientError::Closed),
        }
    }

    /// Queues the event, with the normalised text of its pattern, as NestJS sends it.
    async fn emit(&self, pattern: Pattern, data: Value) -> Result<(), ClientError> {
        let packet = RequestPacket::event(Value::String(pattern.route().to_owned()), data);
        let frame = self.frame_of(&packet)?;
        self.submit(frame, None).await.map(drop)
    }

    /// Abandons an attempt to connect, or fails pending requests, then asks the writer to flush what is queued and
    /// waits for it (rule CL6).
    async fn close(&self) {
        let previous = std::mem::replace(&mut *self.shared.lock(), State::Idle);
        match previous {
            State::Idle => {}
            State::Connecting(attempt) => attempt.task.abort(),
            State::Open(live) => live.close().await,
        }
    }
}

/// What the client and its attempts to connect share.
struct Shared {
    state: Mutex<State>,
    /// Numbers the attempts, so that a finished attempt can tell whether it is still the current one.
    attempts: AtomicU64,
}

impl Shared {
    /// Locks the state. It is never held across an await, and a panic elsewhere leaves it consistent.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where a client is (see the description at the top of this file).
enum State {
    Idle,
    Connecting(Attempt),
    Open(Live),
}

/// An attempt to connect that runs in a task of its own.
struct Attempt {
    id: u64,
    /// Holds the result, once there is one. Callers wait on clones of it.
    outcome: watch::Receiver<Option<Attempted>>,
    task: JoinHandle<()>,
}

/// How an attempt to connect ended, as every waiting caller sees it.
type Attempted = Result<Arc<Connection>, Failure>;

/// Why an attempt did not give a connection. The error of the system cannot be cloned, so callers get a copy.
#[derive(Clone)]
enum Failure {
    /// The service cannot be reached.
    Connect(io::ErrorKind, String),
    /// `close` came first.
    Closed,
}

impl Failure {
    /// Makes the error a caller gets.
    fn into_error(self) -> ClientError {
        match self {
            Self::Connect(kind, message) => ClientError::Connect(io::Error::new(kind, message)),
            Self::Closed => ClientError::Closed,
        }
    }
}

/// Connects, then moves the client to `Open` when this attempt is still the current one, and tells the callers.
/// Moves it back to `Idle` on failure, so that the next call tries again (rule CL1).
async fn run_attempt(
    shared: Arc<Shared>,
    id: u64,
    connecting: BoxFuture<'static, io::Result<TcpStream>>,
    limit: usize,
    finished: watch::Sender<Option<Attempted>>,
) {
    let connected = connecting.await;
    let attempted = {
        let mut state = shared.lock();
        let current = matches!(&*state, State::Connecting(attempt) if attempt.id == id);
        match connected {
            Ok(stream) if current => {
                let live = Live::start(stream, limit);
                let connection = Arc::clone(&live.connection);
                *state = State::Open(live);
                Ok(connection)
            }
            Ok(_) => Err(Failure::Closed),
            Err(error) => {
                if current {
                    *state = State::Idle;
                }
                Err(Failure::Connect(error.kind(), error.to_string()))
            }
        }
    };
    finished.send_replace(Some(attempted));
}

/// An open connection and the task that runs it.
struct Live {
    connection: Arc<Connection>,
    task: JoinHandle<()>,
}

impl Live {
    /// Starts the task of a connection on `stream`.
    fn start(stream: TcpStream, limit: usize) -> Self {
        let (frames, queue) = mpsc::channel(REQUEST_QUEUE);
        let (closing, closing_receiver) = watch::channel(false);
        let pending = Arc::new(Pending::new());
        let task = tokio::spawn(run_connection(
            stream,
            limit,
            queue,
            closing_receiver,
            Arc::clone(&pending),
        ));
        Self {
            connection: Arc::new(Connection {
                frames,
                pending,
                closing,
            }),
            task,
        }
    }

    /// Fails the pending requests, asks the task to flush what is queued and waits for it, at most 5 seconds.
    async fn close(self) {
        let Self {
            connection,
            mut task,
        } = self;
        // Closing first: a caller that sees the table or the queue closed must also see why, and not reconnect.
        connection.closing.send_replace(true);
        connection.pending.fail_all();
        if timeout(CLOSE_TIMEOUT, &mut task).await.is_err() {
            tracing::warn!("a TCP connection did not close within 5 seconds and is cut");
            task.abort();
        }
    }
}

/// What callers share of a connection.
struct Connection {
    /// Frames for the writer. A caller that drops its future cannot leave half a frame: only the writer writes.
    frames: mpsc::Sender<Vec<u8>>,
    pending: Arc<Pending>,
    /// Set by `close`: the writer flushes what is queued and ends.
    closing: watch::Sender<bool>,
}

impl Connection {
    /// Tells whether new requests can still use this connection.
    fn is_open(&self) -> bool {
        !self.frames.is_closed() && self.pending.is_open()
    }
}

/// The result of one request, as the reader delivers it.
type Reply = Result<Value, ClientError>;

/// The table of requests that wait for a response. `None` once the connection has ended.
struct Pending {
    table: Mutex<Option<HashMap<String, oneshot::Sender<Reply>>>>,
}

impl Pending {
    /// Creates the table of a new connection.
    fn new() -> Self {
        Self {
            table: Mutex::new(Some(HashMap::new())),
        }
    }

    /// Locks the table. It is never held across an await, and a panic elsewhere leaves it consistent.
    fn lock(&self) -> MutexGuard<'_, Option<HashMap<String, oneshot::Sender<Reply>>>> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells whether the connection has not ended.
    fn is_open(&self) -> bool {
        self.lock().is_some()
    }

    /// Adds a request. Returns `None` when the connection has ended. The entry is removed when the returned call is
    /// dropped, so a call that gives up leaves nothing behind.
    fn register(self: &Arc<Self>, id: String) -> Option<PendingCall> {
        let (sender, receiver) = oneshot::channel();
        self.lock().as_mut()?.insert(id.clone(), sender);
        Some(PendingCall {
            pending: Arc::clone(self),
            id,
            receiver,
        })
    }

    /// Delivers the reply to the request `id`, if it still waits. Later packets with the same id find nothing.
    fn complete(&self, id: &str, reply: Reply) {
        let sender = self.lock().as_mut().and_then(|table| table.remove(id));
        if let Some(sender) = sender {
            // The caller may have given up.
            let _ = sender.send(reply);
        }
    }

    /// Counts the requests that wait.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().as_ref().map_or(0, HashMap::len)
    }

    /// Takes the table. Dropping its entries wakes every caller, who finds `Closed`.
    fn fail_all(&self) {
        let table = self.lock().take();
        drop(table);
    }
}

/// A request that waits for its response. Forgets the request when dropped.
struct PendingCall {
    pending: Arc<Pending>,
    id: String,
    receiver: oneshot::Receiver<Reply>,
}

impl PendingCall {
    /// Waits for the reply. `Closed` when the connection ended first.
    async fn response(&mut self) -> Reply {
        match (&mut self.receiver).await {
            Ok(reply) => reply,
            Err(_) => Err(ClientError::Closed),
        }
    }
}

impl Drop for PendingCall {
    /// Removes the entry, so that a late response is ignored and the table does not grow.
    fn drop(&mut self) {
        if let Some(table) = self.pending.lock().as_mut() {
            table.remove(&self.id);
        }
    }
}

/// Runs a connection until either direction ends, then fails every pending request.
///
/// The read loop and the write loop are one future each, so neither is restarted. When the writer ended because it
/// was asked to, after flushing and shutting down its side, the connection lingers for a second to let the service
/// close first (see the top of this file).
async fn run_connection<S>(
    stream: S,
    limit: usize,
    queue: mpsc::Receiver<Vec<u8>>,
    closing: watch::Receiver<bool>,
    pending: Arc<Pending>,
) where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let (read, write) = tokio::io::split(stream);
    let mut reader = FrameReader::new(read, limit);
    let flushed = tokio::select! {
        () = read_responses(&mut reader, &pending) => false,
        flushed = write_requests(write, queue, closing) => flushed,
    };
    pending.fail_all();
    if flushed {
        discard_until_closed(reader.stream_mut(), LINGER).await;
    }
}

/// Delivers responses to the requests that wait for them, until the service closes the connection or sends
/// something that is not a frame of the protocol (rule CL4).
async fn read_responses<R: AsyncRead + Unpin>(reader: &mut FrameReader<R>, pending: &Pending) {
    loop {
        let text = match reader.next().await {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    "closing a TCP connection to a service: {}",
                    shown(&error.to_string(), 256)
                );
                return;
            }
        };
        let packet = match ResponsePacket::from_text(&text) {
            Ok(packet) => packet,
            Err(error) => {
                tracing::warn!(
                    "closing a TCP connection to a service: {}",
                    shown(&error.to_string(), 256)
                );
                return;
            }
        };
        let Some(Value::String(id)) = packet.id.clone() else {
            tracing::debug!("ignoring a packet without a text id");
            continue;
        };
        // The first packet with the id ends the call (rule CL3).
        pending.complete(&id, packet.into_result());
    }
}

/// Writes the queued frames, one at a time, until the queue is closed or `close` asks for the end. Then writes what
/// is still queued and shuts down its side, all within 5 seconds. Returns `false` at once when the service does not
/// take data for 30 seconds or the connection fails, and when the end takes too long.
async fn write_requests<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut queue: mpsc::Receiver<Vec<u8>>,
    mut closing: watch::Receiver<bool>,
) -> bool {
    loop {
        let frame = tokio::select! {
            biased;
            _ = closing.wait_for(|requested| *requested) => break,
            frame = queue.recv() => match frame {
                Some(frame) => frame,
                None => break,
            },
        };
        if !write_frame(&mut writer, &frame).await {
            return false;
        }
    }
    queue.close();
    let flush = async {
        // Closed, `recv` still gives what was queued, and waits for a frame that is about to be queued.
        while let Some(frame) = queue.recv().await {
            if !write_frame(&mut writer, &frame).await {
                return false;
            }
        }
        writer.shutdown().await.is_ok()
    };
    timeout(CLOSE_TIMEOUT, flush).await.unwrap_or(false)
}

/// Writes one frame completely. Returns `false` when the connection failed or the service is too slow.
async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, frame: &[u8]) -> bool {
    match write_all_steady(writer, frame).await {
        Ok(()) => true,
        Err(error @ WriteError::Io(_)) => {
            tracing::debug!("a request cannot be written: {error}");
            false
        }
        Err(WriteError::Stalled) => {
            tracing::warn!("a service takes no requests for 30 seconds, the connection is dropped");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::atomic::{AtomicBool, AtomicUsize},
        time::Instant as StdInstant,
    };

    use pravel_common::{ExceptionBody, RpcException};
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, DuplexStream},
        net::{
            TcpListener, TcpSocket,
            tcp::{OwnedReadHalf, OwnedWriteHalf},
        },
        sync::Semaphore,
        time::{Instant, sleep, timeout},
    };

    use super::*;
    use crate::ClientProxy;

    /// The service end of a connection, driven by the test.
    struct Peer {
        reader: FrameReader<OwnedReadHalf>,
        writer: OwnedWriteHalf,
    }

    /// Names the service of the tests.
    enum Math {}

    /// Binds a port and creates a client for it.
    async fn setup() -> (TcpListener, ClientProxy<Math>, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        (
            listener,
            ClientProxy::new(TcpClient::new("127.0.0.1", port)),
            port,
        )
    }

    impl Peer {
        /// Accepts the next connection, waiting at most five seconds.
        async fn accept(listener: &TcpListener) -> Self {
            let (stream, _) = timeout(Duration::from_secs(5), listener.accept())
                .await
                .expect("the client did not connect")
                .unwrap();
            let (read, writer) = stream.into_split();
            Self {
                reader: FrameReader::new(read, usize::MAX),
                writer,
            }
        }

        /// Reads the next packet of the client, waiting at most five seconds.
        async fn packet(&mut self) -> Value {
            let text = timeout(Duration::from_secs(5), self.reader.next())
                .await
                .expect("the client sent nothing")
                .unwrap()
                .expect("the client closed the connection");
            serde_json::from_str(&text).unwrap()
        }

        /// Reads the end of the connection: `true` when the client closed it.
        async fn closed(&mut self) -> bool {
            matches!(
                timeout(Duration::from_secs(5), self.reader.next()).await,
                Ok(Ok(None))
            )
        }

        /// Writes bytes to the client.
        async fn write(&mut self, bytes: &[u8]) {
            self.writer.write_all(bytes).await.unwrap();
        }

        /// Writes a packet as a frame.
        async fn reply(&mut self, packet: Value) {
            self.write(&encode_frame(&packet.to_string(), usize::MAX).unwrap())
                .await;
        }
    }

    /// CL1-a: a service that does not exist fails with `Connect`, and the next call tries again.
    #[tokio::test]
    async fn cl1_a_connect_errors_are_not_remembered() {
        let (listener, proxy, port) = setup().await;
        drop(listener);
        let first = proxy.send::<i64>("sum", [1]).await;
        assert!(matches!(first, Err(ClientError::Connect(_))), "{first:?}");
        assert!(matches!(
            proxy.connect().await,
            Err(ClientError::Connect(_))
        ));
        let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let call = tokio::spawn(async move { proxy.send::<i64>("sum", [1]).await });
        let mut peer = Peer::accept(&listener).await;
        let request = peer.packet().await;
        peer.reply(json!({"id": request["id"], "response": 1, "isDisposed": true}))
            .await;
        assert_eq!(call.await.unwrap().unwrap(), 1);
    }

    /// CL1-b: ten concurrent first calls open one connection.
    #[tokio::test]
    async fn cl1_b_concurrent_first_calls_share_one_connection() {
        let (listener, proxy, _) = setup().await;
        let proxy = Arc::new(proxy);
        let calls: Vec<_> = (0..10)
            .map(|number| {
                let proxy = Arc::clone(&proxy);
                tokio::spawn(async move { proxy.send::<i64>("echo", number).await })
            })
            .collect();
        let mut peer = Peer::accept(&listener).await;
        for _ in 0..10 {
            let request = peer.packet().await;
            peer.reply(
                json!({"id": request["id"], "response": request["data"], "isDisposed": true}),
            )
            .await;
        }
        let mut answers = Vec::new();
        for call in calls {
            answers.push(call.await.unwrap().unwrap());
        }
        answers.sort_unstable();
        assert_eq!(answers, (0..10).collect::<Vec<i64>>());
        let second = timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(second.is_err(), "a second connection was opened");
    }

    /// CL2-a: a call that gave up leaves nothing in the table, its late answer is ignored, and the next call gets its
    /// own answer.
    #[tokio::test]
    async fn cl2_a_a_dropped_send_is_forgotten() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = Arc::new(TcpClient::new("127.0.0.1", port));
        let gave_up = timeout(
            Duration::from_millis(50),
            client.send(Pattern::from("sum"), json!([1])),
        )
        .await;
        assert!(gave_up.is_err());
        let mut peer = Peer::accept(&listener).await;
        let first = peer.packet().await;
        assert_eq!(client.pending_len().await, 0);
        let next = tokio::spawn({
            let client = Arc::clone(&client);
            async move { client.send(Pattern::from("sum"), json!([2])).await }
        });
        let second = peer.packet().await;
        assert_ne!(first["id"], second["id"]);
        // The late answer first, then the real one.
        peer.reply(json!({"id": first["id"], "response": 100, "isDisposed": true}))
            .await;
        peer.reply(json!({"id": second["id"], "response": 2, "isDisposed": true}))
            .await;
        assert_eq!(next.await.unwrap().unwrap(), json!(2));
    }

    /// CL2: many calls that give up never leave entries behind.
    #[tokio::test]
    async fn the_table_does_not_leak() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = TcpClient::new("127.0.0.1", port);
        for _ in 0..200 {
            let call = client.send(Pattern::from("sum"), json!([1]));
            let _ = timeout(Duration::from_millis(1), call).await;
        }
        let _peer = Peer::accept(&listener).await;
        assert_eq!(client.pending_len().await, 0);
    }

    /// CL2-b: a large request that is dropped while it is written arrives whole, so the next call works.
    #[tokio::test]
    async fn cl2_b_a_dropped_large_send_leaves_no_half_frame() {
        let (listener, proxy, _) = setup().await;
        let proxy = Arc::new(proxy);
        let big = "x".repeat(8 * 1024 * 1024);
        proxy.connect().await.unwrap();
        let mut peer = Peer::accept(&listener).await;
        // The frame is queued in the first poll, and the caller gives up while the writer is still writing it:
        // the service does not read yet.
        let gave_up = timeout(Duration::from_millis(5), proxy.send::<i64>("big", &big)).await;
        assert!(gave_up.is_err());
        let call = tokio::spawn({
            let proxy = Arc::clone(&proxy);
            async move { proxy.send::<i64>("small", 1).await }
        });
        let first = peer.packet().await;
        assert_eq!(first["pattern"], "big");
        assert_eq!(first["data"].as_str().map(str::len), Some(big.len()));
        let second = peer.packet().await;
        assert_eq!(second["pattern"], "small");
        peer.reply(json!({"id": second["id"], "response": 3, "isDisposed": true}))
            .await;
        assert_eq!(call.await.unwrap().unwrap(), 3);
    }

    /// CL2-c: requests answered in reverse order each get their own answer.
    #[tokio::test]
    async fn cl2_c_answers_in_any_order() {
        let (listener, proxy, _) = setup().await;
        let proxy = Arc::new(proxy);
        let calls: Vec<_> = (0..100)
            .map(|number| {
                let proxy = Arc::clone(&proxy);
                tokio::spawn(async move { proxy.send::<i64>("echo", number).await })
            })
            .collect();
        let mut peer = Peer::accept(&listener).await;
        let mut requests = Vec::new();
        for _ in 0..100 {
            requests.push(peer.packet().await);
        }
        for request in requests.iter().rev() {
            peer.reply(
                json!({"id": request["id"], "response": request["data"], "isDisposed": true}),
            )
            .await;
        }
        for (number, call) in calls.into_iter().enumerate() {
            assert_eq!(call.await.unwrap().unwrap(), i64::try_from(number).unwrap());
        }
    }

    /// WF3-a, CL3: what the first packet of a call decides.
    #[tokio::test]
    async fn cl3_the_first_packet_ends_the_call() {
        let (listener, proxy, _) = setup().await;
        let proxy = Arc::new(proxy);
        let call = |data: i64| {
            let proxy = Arc::clone(&proxy);
            tokio::spawn(async move { proxy.send::<Value>("x", data).await })
        };
        let calls: Vec<_> = (0..6).map(call).collect();
        let mut peer = Peer::accept(&listener).await;
        let mut ids = HashMap::new();
        for _ in 0..6 {
            let request = peer.packet().await;
            ids.insert(request["data"].as_i64().unwrap(), request["id"].clone());
        }
        let id = |number: i64| ids[&number].clone();
        // 0: a response, then the disposal NestJS may send apart, then a second response that must be ignored.
        peer.reply(json!({"id": id(0), "response": "first"})).await;
        peer.reply(json!({"id": id(0), "isDisposed": true})).await;
        peer.reply(json!({"id": id(0), "response": "second", "isDisposed": true}))
            .await;
        // 1: only a disposal.
        peer.reply(json!({"id": id(1), "isDisposed": true})).await;
        // 2: `err` null with a response.
        peer.reply(json!({"id": id(2), "err": null, "response": 1}))
            .await;
        // 3: the error packet of NestJS for an unknown pattern.
        peer.reply(json!({"id": id(3), "status": "error", "err": "x"}))
            .await;
        // 4: an error object.
        peer.reply(
            json!({"id": id(4), "err": {"status": "error", "message": "bad"}, "isDisposed": true}),
        )
        .await;
        // 5: a response of a number id that nobody waits for does not disturb the others.
        peer.reply(json!({"id": 99, "response": 1})).await;
        peer.reply(json!({"id": id(5), "response": [1], "isDisposed": true}))
            .await;
        let mut results = Vec::new();
        for call in calls {
            results.push(call.await.unwrap());
        }
        assert_eq!(results[0].as_ref().unwrap(), "first");
        assert_eq!(results[1].as_ref().unwrap(), &Value::Null);
        assert_eq!(results[2].as_ref().unwrap(), 1);
        match &results[3] {
            Err(ClientError::Remote(error)) => {
                assert_eq!(error.get_error(), &ExceptionBody::Message("x".to_owned()));
            }
            other => panic!("{other:?}"),
        }
        match &results[4] {
            Err(ClientError::Remote(error)) => assert_eq!(
                error.get_error(),
                &ExceptionBody::Json(json!({"status": "error", "message": "bad"}))
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(results[5].as_ref().unwrap(), &json!([1]));
    }

    /// CL3-b: a response of another type than asked for is `Decode`.
    #[tokio::test]
    async fn cl3_b_a_response_of_another_type() {
        let (listener, proxy, _) = setup().await;
        let call = tokio::spawn(async move { proxy.send::<String>("x", 1).await });
        let mut peer = Peer::accept(&listener).await;
        let request = peer.packet().await;
        peer.reply(json!({"id": request["id"], "response": 5, "isDisposed": true}))
            .await;
        assert!(matches!(call.await.unwrap(), Err(ClientError::Decode(_))));
    }

    /// A client with a time limit fails with `TimedOut` when the service does not answer, for `send` and `emit`,
    /// and its later calls still work. Without a limit the call keeps waiting.
    #[tokio::test]
    async fn a_time_limit_ends_a_call_that_hangs() {
        let (listener, proxy, port) = setup().await;
        let limited = ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port))
            .with_timeout(Duration::from_millis(100));
        let call = tokio::spawn(async move {
            let first = limited.send::<i64>("x", 1).await;
            let second = limited.send::<i64>("x", 2).await;
            (first, second)
        });
        let mut peer = Peer::accept(&listener).await;
        let first = peer.packet().await;
        let second = peer.packet().await;
        assert_ne!(first["id"], second["id"]);
        let (first, second) = call.await.unwrap();
        assert!(matches!(first, Err(ClientError::TimedOut)), "{first:?}");
        assert!(matches!(second, Err(ClientError::TimedOut)), "{second:?}");
        // No limit: the call is still waiting after the same time.
        let waiting = timeout(Duration::from_millis(300), proxy.send::<i64>("x", 3)).await;
        assert!(waiting.is_err());
    }

    /// The time limit covers an `emit` that cannot even connect.
    #[tokio::test]
    async fn a_time_limit_covers_connecting() {
        /// A transport that never gets connected.
        struct Hangs;

        impl ClientTransport for Hangs {
            /// Waits for ever.
            async fn connect(&self) -> Result<(), ClientError> {
                std::future::pending().await
            }

            /// Waits for ever.
            async fn send(&self, _pattern: Pattern, _data: Value) -> Result<Value, ClientError> {
                std::future::pending().await
            }

            /// Waits for ever.
            async fn emit(&self, _pattern: Pattern, _data: Value) -> Result<(), ClientError> {
                std::future::pending().await
            }

            /// Does nothing.
            async fn close(&self) {}
        }

        let proxy = ClientProxy::<Math>::new(Hangs).with_timeout(Duration::from_millis(100));
        let result = proxy.emit("x", 1).await;
        assert!(matches!(result, Err(ClientError::TimedOut)), "{result:?}");
        let result = proxy.connect().await;
        assert!(matches!(result, Err(ClientError::TimedOut)), "{result:?}");
    }

    /// A time limit that cannot be added to the clock does not panic: the call is not limited.
    #[tokio::test]
    async fn a_huge_time_limit_is_no_limit() {
        let (listener, _, port) = setup().await;
        let proxy =
            ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port)).with_timeout(Duration::MAX);
        let call = tokio::spawn(async move { proxy.send::<i64>("x", 1).await });
        let mut peer = Peer::accept(&listener).await;
        let request = peer.packet().await;
        peer.reply(json!({"id": request["id"], "response": 5, "isDisposed": true}))
            .await;
        assert_eq!(call.await.unwrap().unwrap(), 5);
    }

    /// CL4-a: when the service closes the connection, pending calls fail with `Closed` at once, and the next call
    /// connects again.
    #[tokio::test]
    async fn cl4_a_a_closed_connection_fails_pending_calls() {
        let (listener, proxy, _) = setup().await;
        let proxy = Arc::new(proxy);
        let calls: Vec<_> = (0..2)
            .map(|number| {
                let proxy = Arc::clone(&proxy);
                tokio::spawn(async move { proxy.send::<i64>("x", number).await })
            })
            .collect();
        let mut peer = Peer::accept(&listener).await;
        peer.packet().await;
        peer.packet().await;
        drop(peer);
        for call in calls {
            let result = timeout(Duration::from_secs(2), call)
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(result, Err(ClientError::Closed)), "{result:?}");
        }
        let again = tokio::spawn({
            let proxy = Arc::clone(&proxy);
            async move { proxy.send::<i64>("x", 1).await }
        });
        let mut peer = Peer::accept(&listener).await;
        let request = peer.packet().await;
        peer.reply(json!({"id": request["id"], "response": 8, "isDisposed": true}))
            .await;
        assert_eq!(again.await.unwrap().unwrap(), 8);
    }

    /// CL4-b: garbage from the service closes the connection like a close does.
    #[tokio::test]
    async fn cl4_b_garbage_closes_the_connection() {
        let (listener, proxy, _) = setup().await;
        let call = tokio::spawn(async move { proxy.send::<i64>("x", 1).await });
        let mut peer = Peer::accept(&listener).await;
        peer.packet().await;
        peer.write(b"abc#{}").await;
        let result = timeout(Duration::from_secs(2), call)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(result, Err(ClientError::Closed)), "{result:?}");
        assert!(peer.closed().await);
    }

    /// CL5-a, WF3-b: an event is written before `close` disconnects, with a normalised pattern and no id.
    #[tokio::test]
    async fn cl5_a_emit_then_close_delivers_the_event() {
        let (listener, proxy, _) = setup().await;
        proxy
            .emit(json!({"role": "x", "cmd": "sum"}), json!({"id": 1}))
            .await
            .unwrap();
        // The service closes when it has seen the end, so `close` does not wait for its linger.
        let service = async {
            let mut peer = Peer::accept(&listener).await;
            let event = peer.packet().await;
            assert_eq!(
                event,
                json!({"pattern": r#"{"cmd":"sum","role":"x"}"#, "data": {"id": 1}})
            );
            peer.closed().await
        };
        let (closed_by_client, ()) = tokio::join!(service, proxy.close());
        assert!(closed_by_client);
    }

    /// CL6-a: `close` fails pending calls, is safe to repeat, and a later call reconnects.
    #[tokio::test]
    async fn cl6_a_close_fails_pending_calls_and_can_repeat() {
        let (listener, proxy, _) = setup().await;
        let proxy = Arc::new(proxy);
        let pending = tokio::spawn({
            let proxy = Arc::clone(&proxy);
            async move { proxy.send::<i64>("x", 1).await }
        });
        let mut peer = Peer::accept(&listener).await;
        peer.packet().await;
        let (closed_by_client, ()) = tokio::join!(
            async {
                let closed = peer.closed().await;
                drop(peer);
                closed
            },
            proxy.close()
        );
        proxy.close().await;
        let result = pending.await.unwrap();
        assert!(matches!(result, Err(ClientError::Closed)), "{result:?}");
        assert!(closed_by_client);
        let again = tokio::spawn({
            let proxy = Arc::clone(&proxy);
            async move { proxy.send::<i64>("x", 1).await }
        });
        let mut peer = Peer::accept(&listener).await;
        let request = peer.packet().await;
        peer.reply(json!({"id": request["id"], "response": 4, "isDisposed": true}))
            .await;
        assert_eq!(again.await.unwrap().unwrap(), 4);
        let never = ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", 1));
        never.close().await;
    }

    /// CL9-a: data above the limit or that cannot be serialized is `Encode`, and nothing is sent, not even a
    /// connection.
    #[tokio::test]
    async fn cl9_a_unsendable_data_is_encode() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let proxy =
            ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port).max_message_size(100));
        let large = proxy.send::<i64>("x", "y".repeat(200)).await;
        assert!(matches!(large, Err(ClientError::Encode(_))), "{large:?}");
        let event = proxy.emit("x", "y".repeat(200)).await;
        assert!(matches!(event, Err(ClientError::Encode(_))));
        let unserializable: HashMap<(i32, i32), i32> = HashMap::from([((1, 2), 3)]);
        let result = proxy.send::<i64>("x", unserializable).await;
        assert!(matches!(result, Err(ClientError::Encode(_))), "{result:?}");
        let accepted = timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(accepted.is_err(), "a connection was opened");
    }

    /// The errors of a client describe themselves and name their causes.
    #[test]
    fn errors_display() {
        let remote = ClientError::Remote(RpcException::new("bad"));
        assert!(remote.to_string().contains("bad"));
        assert!(std::error::Error::source(&remote).is_none());
        assert!(std::error::Error::source(&ClientError::Closed).is_none());
        let io = ClientError::Connect(std::io::Error::other("refused"));
        assert!(std::error::Error::source(&io).is_some());
    }

    /// TS9, for the client: a response that stops in the middle closes the connection after 30 seconds, and the
    /// callers find `Closed`.
    #[tokio::test(start_paused = true)]
    async fn ts9_the_client_closes_a_stalled_response() {
        let (service, client) = tokio::io::duplex(1024);
        let (frames, queue) = mpsc::channel(4);
        let (closing_sender, closing) = watch::channel(false);
        let pending = Arc::new(Pending::new());
        let mut call = pending.register("1".to_owned()).unwrap();
        let task = tokio::spawn(run_connection(
            client,
            1 << 20,
            queue,
            closing,
            Arc::clone(&pending),
        ));
        let (_read, mut write): (_, tokio::io::WriteHalf<DuplexStream>) = tokio::io::split(service);
        write.write_all(b"40#{\"id\"").await.unwrap();
        let begun = Instant::now();
        assert!(matches!(call.response().await, Err(ClientError::Closed)));
        assert_eq!(begun.elapsed().as_secs(), 30);
        task.await.unwrap();
        drop((frames, closing_sender));
    }

    /// A service that takes no request for 30 seconds is dropped, and the callers find `Closed`.
    #[tokio::test(start_paused = true)]
    async fn a_service_that_takes_no_requests_is_dropped() {
        let (_service, client) = tokio::io::duplex(8);
        let (frames, queue) = mpsc::channel(4);
        let (_closing_sender, closing) = watch::channel(false);
        let pending = Arc::new(Pending::new());
        let mut call = pending.register("1".to_owned()).unwrap();
        let task = tokio::spawn(run_connection(
            client,
            1 << 20,
            queue,
            closing,
            Arc::clone(&pending),
        ));
        frames.send(vec![b'x'; 100]).await.unwrap();
        let begun = Instant::now();
        assert!(matches!(call.response().await, Err(ClientError::Closed)));
        assert_eq!(begun.elapsed().as_secs(), 30);
        task.await.unwrap();
        let started = StdInstant::now();
        sleep(Duration::from_millis(1)).await;
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Counts its calls and waits for a permit of `gate` before it fails with `refused` or connects to `address`.
    fn gated_connector(
        address: std::net::SocketAddr,
        gate: &Arc<Semaphore>,
        calls: &Arc<AtomicUsize>,
        refuse: bool,
    ) -> Connector {
        let (gate, calls) = (Arc::clone(gate), Arc::clone(calls));
        Box::new(move || {
            let (gate, calls) = (Arc::clone(&gate), Arc::clone(&calls));
            Box::pin(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                if let Ok(permit) = gate.acquire().await {
                    permit.forget();
                }
                if refuse {
                    return Err(io::Error::from(io::ErrorKind::ConnectionRefused));
                }
                TcpStream::connect(address).await
            })
        })
    }

    /// Tells when a connection attempt is dropped: sets the flag.
    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        /// Sets the flag.
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A connector whose first attempt never ends and drops `flag` when it is dropped; later attempts connect.
    fn hanging_connector(
        address: std::net::SocketAddr,
        flag: &Arc<AtomicBool>,
        calls: &Arc<AtomicUsize>,
    ) -> Connector {
        let (flag, calls) = (Arc::clone(flag), Arc::clone(calls));
        Box::new(move || {
            let hang = calls.fetch_add(1, Ordering::SeqCst) == 0;
            let flag = DropFlag(Arc::clone(&flag));
            Box::pin(async move {
                if hang {
                    let _flag = flag;
                    return std::future::pending().await;
                }
                TcpStream::connect(address).await
            })
        })
    }

    /// Lets the tasks of the test run for a moment.
    async fn settle() {
        sleep(Duration::from_millis(20)).await;
    }

    /// M5, CL1: callers that wait together share one attempt and its failure; the next call tries again.
    #[tokio::test]
    async fn m5_callers_share_a_failed_attempt() {
        let (gate, calls) = (Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0)));
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], 1));
        let client = Arc::new(
            TcpClient::new("127.0.0.1", 1)
                .with_connector(gated_connector(address, &gate, &calls, true)),
        );
        let callers: Vec<_> = (0..3)
            .map(|_| {
                let client = Arc::clone(&client);
                tokio::spawn(async move { client.connect().await })
            })
            .collect();
        wait_until(|| calls.load(Ordering::SeqCst) == 1).await;
        settle().await;
        gate.add_permits(1);
        for caller in callers {
            match caller.await.unwrap() {
                Err(ClientError::Connect(error)) => {
                    assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        gate.add_permits(1);
        assert!(client.connect().await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// M6, CL1: a caller that gives up does not end the attempt: the next call joins it.
    #[tokio::test]
    async fn m6_a_caller_that_gives_up_does_not_end_the_attempt() {
        let (listener, _, port) = setup().await;
        let (gate, calls) = (Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0)));
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let client = TcpClient::new("127.0.0.1", port)
            .with_connector(gated_connector(address, &gate, &calls, false));
        let gave_up = timeout(Duration::from_millis(20), client.connect()).await;
        assert!(gave_up.is_err());
        gate.add_permits(1);
        client.connect().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _peer = Peer::accept(&listener).await;
        let second = timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(second.is_err(), "a second connection was opened");
    }

    /// M5, CL6: `close` abandons an attempt at once, its callers fail with `Closed`, and a later call connects.
    #[tokio::test]
    async fn m5_close_abandons_a_running_attempt() {
        let (listener, _, port) = setup().await;
        let (flag, calls) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
        );
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let client = Arc::new(
            TcpClient::new("127.0.0.1", port)
                .with_connector(hanging_connector(address, &flag, &calls)),
        );
        let caller = tokio::spawn({
            let client = Arc::clone(&client);
            async move { client.send(Pattern::from("x"), json!(1)).await }
        });
        wait_until(|| calls.load(Ordering::SeqCst) == 1).await;
        timeout(Duration::from_secs(1), client.close())
            .await
            .expect("`close` waited for the attempt");
        let result = caller.await.unwrap();
        assert!(matches!(result, Err(ClientError::Closed)), "{result:?}");
        wait_until(|| flag.load(Ordering::SeqCst)).await;
        client.connect().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let _peer = Peer::accept(&listener).await;
    }

    /// M5: dropping the client aborts an attempt, and ends an open connection, so that no task outlives it.
    #[tokio::test]
    async fn m5_a_dropped_client_leaves_no_task() {
        let (listener, _, port) = setup().await;
        let (flag, calls) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
        );
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let client = TcpClient::new("127.0.0.1", port)
            .with_connector(hanging_connector(address, &flag, &calls));
        let gave_up = timeout(Duration::from_millis(20), client.connect()).await;
        assert!(gave_up.is_err());
        drop(client);
        settle().await;
        assert!(
            flag.load(Ordering::SeqCst),
            "the attempt outlives the client"
        );
        let client = TcpClient::new("127.0.0.1", port);
        client.connect().await.unwrap();
        let mut peer = Peer::accept(&listener).await;
        drop(client);
        assert!(peer.closed().await, "the connection outlives the client");
    }

    /// S7: a request that finds its connection gone before the frame was queued connects again once, instead of
    /// failing with `Closed`.
    #[tokio::test]
    async fn s7_a_send_whose_connection_ends_while_queuing_connects_again() {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(8192).unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = socket.listen(128).unwrap();
        let address = listener.local_addr().unwrap();
        let connector: Connector = Box::new(move || {
            Box::pin(async move {
                let socket = TcpSocket::new_v4()?;
                socket.set_send_buffer_size(8192)?;
                socket.connect(address).await
            })
        });
        let client = Arc::new(TcpClient::new("127.0.0.1", 1).with_connector(connector));
        let big = "e".repeat(64 * 1024);
        // The first service does not read: the writer stalls, the queue fills, and the last emits wait for room.
        let emits: Vec<_> = (0..72)
            .map(|_| {
                let (client, big) = (Arc::clone(&client), big.clone());
                tokio::spawn(async move { client.emit(Pattern::from("e"), json!(big)).await })
            })
            .collect();
        let (first, _) = listener.accept().await.unwrap();
        sleep(Duration::from_millis(200)).await;
        assert!(
            emits.iter().any(|emit| !emit.is_finished()),
            "no emit waits"
        );
        // It goes away, and the writer notices.
        drop(first);
        let service = tokio::spawn(async move {
            let (second, _) = listener.accept().await.unwrap();
            let mut reader = FrameReader::new(second, usize::MAX);
            let mut frames = 0;
            while let Ok(Ok(Some(_))) = timeout(Duration::from_secs(2), reader.next()).await {
                frames += 1;
            }
            frames
        });
        for emit in emits {
            let result = timeout(Duration::from_secs(5), emit)
                .await
                .unwrap()
                .unwrap();
            assert!(result.is_ok(), "{result:?}");
        }
        drop(client);
        assert!(service.await.unwrap() > 0);
    }

    /// M1: a service that reads slowly but steadily is not cut: the frame is written however long that takes.
    #[tokio::test(start_paused = true)]
    async fn m1_a_slow_but_steady_service_gets_its_request() {
        let (service, client) = tokio::io::duplex(16);
        let (frames, queue) = mpsc::channel(4);
        let (closing_sender, closing) = watch::channel(false);
        let writing = tokio::spawn(write_requests(client, queue, closing));
        frames.send(vec![b'x'; 1000]).await.unwrap();
        let (mut read, _write) = tokio::io::split(service);
        let mut received = 0;
        let mut chunk = [0_u8; 16];
        let begun = Instant::now();
        while received < 1000 {
            sleep(Duration::from_secs(10)).await;
            let count = read.read(&mut chunk).await.unwrap();
            assert!(count > 0, "the client cut a slow service");
            received += count;
        }
        assert!(begun.elapsed() > Duration::from_secs(300));
        closing_sender.send_replace(true);
        assert!(
            writing.await.unwrap(),
            "the client gave up on a slow service"
        );
    }

    /// Polls `condition` until it holds, at most ten seconds.
    async fn wait_until(mut condition: impl FnMut() -> bool) {
        let begun = StdInstant::now();
        while !condition() {
            assert!(
                begun.elapsed() < Duration::from_secs(10),
                "the condition never held"
            );
            sleep(Duration::from_millis(1)).await;
        }
    }

    /// Callers that wait for room in a full queue fail with `Closed` when `close` runs, and open no connection.
    #[tokio::test]
    async fn close_ends_callers_waiting_for_room() {
        for events in [false, true] {
            let socket = TcpSocket::new_v4().unwrap();
            socket.set_recv_buffer_size(8192).unwrap();
            socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            let listener = socket.listen(128).unwrap();
            let port = listener.local_addr().unwrap().port();
            let connector: Connector = Box::new(move || {
                Box::pin(async move {
                    let socket = TcpSocket::new_v4()?;
                    socket.set_send_buffer_size(8192)?;
                    socket.connect(([127, 0, 0, 1], port).into()).await
                })
            });
            let client = Arc::new(TcpClient::new("127.0.0.1", port).with_connector(connector));
            client.connect().await.unwrap();
            let (first, _) = listener.accept().await.unwrap();
            // The service reads nothing: frames are queued until the writer is stuck and the queue is full.
            let packet = RequestPacket::event(json!("x"), json!("a".repeat(64 * 1024)));
            let frame = client.frame_of(&packet).unwrap();
            for _ in 0..REQUEST_QUEUE + 8 {
                let (client, frame) = (Arc::clone(&client), frame.clone());
                tokio::spawn(async move { client.submit(frame, None).await.map(drop) });
            }
            wait_until(|| match &*client.shared.lock() {
                State::Open(live) => live.connection.frames.capacity() == 0,
                _ => false,
            })
            .await;
            // Small data: every waiter is in the queue for room after its first poll.
            let waiters: Vec<_> = (0..8)
                .map(|_| {
                    let client = Arc::clone(&client);
                    tokio::spawn(async move {
                        if events {
                            client.emit(Pattern::from("x"), json!(1)).await
                        } else {
                            client.send(Pattern::from("x"), json!(1)).await.map(drop)
                        }
                    })
                })
                .collect();
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
            assert!(
                waiters.iter().all(|waiter| !waiter.is_finished()),
                "events: {events}"
            );
            let service = tokio::spawn(async move {
                let mut first = first;
                let mut chunk = vec![0_u8; 1 << 16];
                while first.read(&mut chunk).await.is_ok_and(|read| read > 0) {}
            });
            client.close().await;
            for waiter in waiters {
                let result = timeout(Duration::from_secs(5), waiter)
                    .await
                    .unwrap()
                    .unwrap();
                assert!(
                    matches!(result, Err(ClientError::Closed)),
                    "events: {events}: {result:?}"
                );
            }
            let again = timeout(Duration::from_millis(300), listener.accept()).await;
            assert!(
                again.is_err(),
                "a caller reconnected after close, events: {events}"
            );
            service.abort();
        }
    }

    /// A state that waits for an attempt whose task is gone is replaced by a new attempt.
    #[tokio::test]
    async fn a_dead_attempt_is_not_joined() {
        let (listener, _, port) = setup().await;
        let client = TcpClient::new("127.0.0.1", port);
        {
            let (_finished, outcome) = watch::channel(None);
            let task = tokio::spawn(async {});
            *client.shared.lock() = State::Connecting(Attempt {
                id: 99,
                outcome,
                task,
            });
        }
        timeout(Duration::from_secs(2), client.connect())
            .await
            .unwrap()
            .unwrap();
        let _peer = Peer::accept(&listener).await;
    }

    /// Text from the service is cut in the log.
    #[tokio::test]
    async fn a_malformed_response_is_logged_cut() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let (listener, proxy, _) = setup().await;
        let call = tokio::spawn(async move { proxy.send::<i64>("x", 1).await });
        let mut peer = Peer::accept(&listener).await;
        peer.packet().await;
        peer.reply(json!({"id": "0", "isDisposed": "A".repeat(100_000)}))
            .await;
        peer.write(b"3#[1]").await;
        let _ = timeout(Duration::from_secs(2), call).await;
        let events = captured.events();
        assert!(
            events.iter().all(|(_, text)| text.len() < 2000),
            "{events:?}"
        );
    }
}

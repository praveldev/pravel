//! The server side of the TCP transport (`ServerTCP`).
//!
//! # One connection
//!
//! A connection is served by a reader, one task per message and a writer. It goes through three states:
//!
//! 1. **Reading.** The reader takes, one after the other, a slot (message count, rule TS3), a frame, room in the budget
//!    of running text (rule TS3) and a pause until at most 1 MiB of answers wait (rules TS3 and TS4), and starts a task
//!    for the message. While it waits for any of these it reads nothing, and TCP slows the sender down. The task holds
//!    the slot and the text budget until its answer is queued. It ends when the server asks to stop, the peer closes,
//!    sends something that is no frame (rule TS1), or is gone (writer failed, or more than 128 MiB of answers wait).
//! 2. **Draining.** Nothing more is read. The reader drops its handle on the answer queue and waits for the writer,
//!    which ends when the last message task has dropped its own handle, so awaiting it waits for every handler.
//!    The queue is unbounded in frames but bounded in bytes by the rules above, so a message task never waits for
//!    the writer, and no budget waits for a task that waits for another: the only thing the reader waits for are tasks
//!    that run to their end, and the peer, who is cut after 30 seconds without progress.
//! 3. **Closing.** The writer has shut down the writing side, so the peer sees the end. The reader reads and discards
//!    what the peer still sends until it closes, for one second at most; a socket closed with unread input resets the
//!    connection and the peer may lose answers it has not read yet. A peer that is gone is not waited for.

use std::{future::Future, io, net::SocketAddr, sync::Arc, time::Duration};

use pravel_common::{BoxFuture, Value};
use pravel_core::RunningServer;
use serde_json::json;
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
    sync::{Semaphore, mpsc, watch},
    task::{JoinError, JoinSet},
    time::{sleep, timeout},
};

use super::{
    DEFAULT_MAX_MESSAGE_SIZE, TcpContext,
    frame::{
        FrameReader, LINGER, WRITE_STALL_TIMEOUT, WriteError, discard_until_closed, encode_frame,
        write_all_steady,
    },
};
use crate::{MessageRouter, RequestKind, RequestPacket, ResponsePacket, Transport, router::shown};

/// How many messages of one connection run at a time unless told otherwise (`maxConcurrentMessages`).
const DEFAULT_MAX_CONCURRENT_MESSAGES: usize = 1000;

/// The server starts no message while more than this many bytes of answers wait to be written (rule TS3).
const ANSWERS_PAUSE: usize = 1024 * 1024;

/// A peer is dropped when more than this many bytes of answers wait to be written, unless it is one answer alone
/// (rule TS4, `maxSendBufferSize`).
const ANSWERS_DROP: usize = 128 * 1024 * 1024;

/// The text of the running messages of a connection may take this many times the size of a message (rule TS3).
const TEXT_BUDGET_FACTOR: usize = 4;

/// How long the server waits after a failed `accept` (rule TS6).
const ACCEPT_RETRY: Duration = Duration::from_secs(1);

/// What the caller gets when the answer cannot be sent (rules RX2 and TS5).
const INTERNAL_ERROR: &str = "Internal server error";

/// Receives messages over TCP, compatible with NestJS's `Transport.TCP`.
pub struct TcpServer {
    source: Source,
    max_message_size: usize,
    max_concurrent_messages: usize,
}

/// Where the server listens.
enum Source {
    /// Binds when the server starts.
    Address {
        /// Host name or address.
        host: String,
        /// Port.
        port: u16,
    },
    /// A listener bound by the caller.
    Listener(TcpListener),
}

impl TcpServer {
    /// Listens on a host name or address, and a port. There is no authentication: do not expose it to the internet.
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self::with_source(Source::Address {
            host: host.into(),
            port,
        })
    }

    /// Uses a bound listener, for example one on port 0 in tests.
    pub fn from_listener(listener: TcpListener) -> Self {
        Self::with_source(Source::Listener(listener))
    }

    /// Creates a server with the default limits.
    fn with_source(source: Source) -> Self {
        Self {
            source,
            max_message_size: DEFAULT_MAX_MESSAGE_SIZE,
            max_concurrent_messages: DEFAULT_MAX_CONCURRENT_MESSAGES,
        }
    }

    /// Sets the maximum size of a message in bytes (`maxBufferSize`). The default is 16 MiB.
    pub fn max_message_size(mut self, bytes: usize) -> Self {
        self.max_message_size = bytes;
        self
    }

    /// Sets how many messages of one connection run at a time (`maxConcurrentMessages`). The default is 1000.
    /// 0 counts as 1; in NestJS it lifts the limit.
    pub fn max_concurrent_messages(mut self, count: usize) -> Self {
        self.max_concurrent_messages = count;
        self
    }
}

impl Transport for TcpServer {
    /// Names the address when the server binds it itself.
    fn address(&self) -> Option<String> {
        match &self.source {
            Source::Address { host, port } => Some(format!("tcp://{host}:{port}")),
            Source::Listener(_) => None,
        }
    }

    /// Binds when needed, logs the address (rule TS8) and returns the future that accepts connections.
    async fn listen(
        self,
        router: MessageRouter,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<RunningServer> {
        let listener = match self.source {
            Source::Address { host, port } => TcpListener::bind((host.as_str(), port)).await?,
            Source::Listener(listener) => listener,
        };
        match listener.local_addr() {
            Ok(address) => tracing::info!("microservice listening on tcp://{address}"),
            Err(error) => tracing::warn!("microservice listening on an unknown address: {error}"),
        }
        let limits = Limits::new(self.max_message_size, self.max_concurrent_messages);
        Ok(Box::pin(accept_connections(
            listener, router, shutdown, limits,
        )))
    }
}

/// The settings every connection gets.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// The largest text of a message, in bytes.
    message_size: usize,
    /// How many messages of a connection run at the same time. Brought into the range the semaphore accepts.
    concurrent_messages: usize,
    /// No message is started while more bytes of answers than this wait to be written.
    answers_pause: usize,
    /// A peer is dropped when more bytes of answers than this wait, unless it is one answer alone.
    answers_drop: usize,
}

impl Limits {
    /// Creates the limits of a server with the standard limits for answers.
    fn new(message_size: usize, concurrent_messages: usize) -> Self {
        Self {
            message_size,
            concurrent_messages,
            answers_pause: ANSWERS_PAUSE,
            answers_drop: ANSWERS_DROP,
        }
    }
}

/// Something connections can be accepted from, so that a test can make `accept` fail.
trait Accept: Send + 'static {
    /// The connection it hands out.
    type Stream: AsyncRead + AsyncWrite + Send + Unpin + 'static;

    /// Waits for the next connection and the address of its peer.
    fn accept(&self) -> impl Future<Output = io::Result<(Self::Stream, SocketAddr)>> + Send;
}

impl Accept for TcpListener {
    type Stream = tokio::net::TcpStream;

    /// Accepts a connection and turns off Nagle's algorithm, as answers are written whole.
    async fn accept(&self) -> io::Result<(Self::Stream, SocketAddr)> {
        let (stream, peer) = TcpListener::accept(self).await?;
        if let Err(error) = stream.set_nodelay(true) {
            tracing::debug!("cannot set TCP_NODELAY for {peer}: {error}");
        }
        Ok((stream, peer))
    }
}

/// Tells whether a failed `accept` concerns one peer only: a connection that was refused, aborted or reset before it
/// was accepted. The next `accept` is not affected, so the server tries again at once (rule TS6).
fn concerns_one_peer(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// Logs a connection task that ended by a panic or was cancelled.
fn log_ended(ended: Result<(), JoinError>) {
    if let Err(error) = ended {
        if error.is_panic() {
            tracing::error!("a connection task panicked: {error}");
        } else {
            tracing::debug!("a connection task was cancelled: {error}");
        }
    }
}

/// Accepts connections until `shutdown` resolves, then stops accepting, tells the connections to stop reading and
/// waits until each has answered the messages it took (rule TS7).
async fn accept_connections<L: Accept>(
    listener: L,
    router: MessageRouter,
    mut shutdown: BoxFuture<'static, ()>,
    limits: Limits,
) -> io::Result<()> {
    let (stop, stopped) = watch::channel(false);
    let mut connections: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            () = &mut shutdown => break,
            Some(ended) = connections.join_next(), if !connections.is_empty() => log_ended(ended),
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    connections.spawn(serve_connection(
                        stream,
                        peer,
                        router.clone(),
                        limits,
                        stopped.clone(),
                    ));
                }
                Err(error) if concerns_one_peer(&error) => {
                    tracing::debug!("a connection was lost before it was accepted: {error}");
                }
                Err(error) => {
                    tracing::warn!("cannot accept a connection, trying again in a second: {error}");
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = sleep(ACCEPT_RETRY) => {}
                    }
                }
            },
        }
    }
    drop(listener);
    stop.send_replace(true);
    while let Some(ended) = connections.join_next().await {
        log_ended(ended);
    }
    Ok(())
}

/// Resolves when the server asks connections to stop, or has gone away.
async fn stop_requested(stop: &mut watch::Receiver<bool>) {
    // An error means the sender is gone, which also means: stop.
    let _ = stop.wait_for(|requested| *requested).await.is_ok();
}

/// What the three tasks of a connection share about the answers.
#[derive(Debug, Default)]
struct Backlog {
    /// Bytes of answers that were queued and not yet written.
    unsent: usize,
    /// The peer is treated as gone: it takes no answers, or too many wait for it.
    gone: bool,
}

/// Resolves when the peer is treated as gone.
async fn peer_gone(backlog: &mut watch::Receiver<Backlog>) {
    // An error means that nobody can update the state any more, and nobody will write.
    let _ = backlog.wait_for(|state| state.gone).await.is_ok();
}

/// Resolves when at most `limit` bytes of answers wait to be written.
async fn answers_below(backlog: &mut watch::Receiver<Backlog>, limit: usize) {
    let _ = backlog
        .wait_for(|state| state.unsent <= limit)
        .await
        .is_ok();
}

/// The queue of answers of one connection. Cloned for every message.
#[derive(Clone)]
struct Answers {
    frames: mpsc::UnboundedSender<Vec<u8>>,
    backlog: Arc<watch::Sender<Backlog>>,
    peer: SocketAddr,
    /// See [`Limits::answers_drop`].
    drop_above: usize,
}

impl Answers {
    /// Queues a frame for the writer and counts its bytes. When that makes more than the limit wait, and the frame is
    /// not the only one, the peer is treated as gone and the frame is discarded (rule TS4).
    fn queue(&self, frame: Vec<u8>) {
        let size = frame.len();
        let mut accepted = false;
        let mut overflow = false;
        self.backlog.send_modify(|state| {
            if state.gone {
                return;
            }
            if state.unsent > 0 && state.unsent.saturating_add(size) > self.drop_above {
                state.gone = true;
                overflow = true;
            } else {
                state.unsent = state.unsent.saturating_add(size);
                accepted = true;
            }
        });
        if overflow {
            tracing::warn!(
                "more than {} bytes of answers wait for {}, the connection is dropped",
                self.drop_above,
                self.peer
            );
        }
        // The writer ends only when every sender is gone, so this cannot fail while one is held.
        if accepted && self.frames.send(frame).is_err() {
            tracing::debug!("an answer was dropped: the writer has ended");
        }
    }
}

/// Stops the reader when the server asks to, or when the peer is gone.
struct Control {
    stop: watch::Receiver<bool>,
    gone: watch::Receiver<Backlog>,
}

impl Control {
    /// Runs `work` unless the server asks to stop, or the peer is gone, first. Returns `None` then.
    async fn run<T>(&mut self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            () = stop_requested(&mut self.stop) => None,
            () = peer_gone(&mut self.gone) => None,
            value = work => Some(value),
        }
    }
}

/// How many bytes of the text of running messages the connection may hold: a semaphore whose permits stand for
/// `unit` bytes each, so that any limit fits the number of permits the semaphore accepts (rule TS3).
struct TextBudget {
    permits: Arc<Semaphore>,
    unit: usize,
    capacity: u32,
}

impl TextBudget {
    /// Creates the budget of four times `message_size`.
    fn new(message_size: usize) -> Self {
        let most = Semaphore::MAX_PERMITS.min(usize::try_from(u32::MAX).unwrap_or(usize::MAX));
        let bytes = message_size.saturating_mul(TEXT_BUDGET_FACTOR);
        let unit = bytes.div_ceil(most).max(1);
        let capacity = (bytes / unit).clamp(1, most);
        Self {
            permits: Arc::new(Semaphore::new(capacity)),
            unit,
            capacity: u32::try_from(capacity).unwrap_or(u32::MAX),
        }
    }

    /// Returns the number of permits a text of `bytes` needs. Never more than all of them, so one message alone
    /// always fits.
    fn permits_for(&self, bytes: usize) -> u32 {
        u32::try_from(bytes.div_ceil(self.unit))
            .unwrap_or(u32::MAX)
            .clamp(1, self.capacity)
    }
}

/// Aborts its task when dropped, so that a connection task that is aborted does not leave its writer behind. A task
/// that is awaited to its end is not affected.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    /// Aborts the task, which does nothing when it has ended.
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Serves one connection until the peer or the server ends it, then answers what is still running (see the
/// description of the states at the top of this file).
async fn serve_connection<S>(
    stream: S,
    peer: SocketAddr,
    router: MessageRouter,
    limits: Limits,
    stop: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let (read, write) = tokio::io::split(stream);
    let (frames, queue) = mpsc::unbounded_channel();
    let backlog = Arc::new(watch::channel(Backlog::default()).0);
    let answers = Answers {
        frames,
        backlog: Arc::clone(&backlog),
        peer,
        drop_above: limits.answers_drop,
    };
    let mut writer = AbortOnDrop(tokio::spawn(write_answers(
        write,
        queue,
        Arc::clone(&backlog),
    )));
    let mut reader = FrameReader::new(read, limits.message_size);
    read_messages(&mut reader, peer, &router, limits, stop, &answers).await;
    drop(answers);
    // The writer ends when every message task has dropped its sender and the queue is empty.
    log_ended((&mut writer.0).await);
    if !backlog.borrow().gone {
        discard_until_closed(reader.stream_mut(), LINGER).await;
    }
}

/// The reading state of a connection: starts a task for every message until the server asks to stop, the peer
/// closes or is gone, or a frame is malformed.
async fn read_messages<R: AsyncRead + Unpin>(
    reader: &mut FrameReader<R>,
    peer: SocketAddr,
    router: &MessageRouter,
    limits: Limits,
    stop: watch::Receiver<bool>,
    answers: &Answers,
) {
    let mut control = Control {
        stop,
        gone: answers.backlog.subscribe(),
    };
    let mut waiting = answers.backlog.subscribe();
    let slots = Arc::new(Semaphore::new(
        limits.concurrent_messages.clamp(1, Semaphore::MAX_PERMITS),
    ));
    let budget = TextBudget::new(limits.message_size);
    loop {
        // Room first: at a limit the server stops reading and TCP slows the sender down (rule TS3).
        let Some(Ok(slot)) = control.run(Arc::clone(&slots).acquire_owned()).await else {
            break;
        };
        let text = match control.run(reader.next()).await {
            Some(Ok(Some(text))) => text,
            Some(Ok(None)) | None => break,
            Some(Err(error)) => {
                tracing::warn!(
                    "closing the connection from {peer}: {}",
                    shown(&error.to_string(), 256)
                );
                break;
            }
        };
        // A message larger than what is free waits. One message alone always fits.
        let wanted = budget.permits_for(text.len());
        let Some(Ok(text_permits)) = control
            .run(Arc::clone(&budget.permits).acquire_many_owned(wanted))
            .await
        else {
            break;
        };
        let packet = match RequestPacket::from_text(&text) {
            Ok(packet) => packet,
            Err(error) => {
                tracing::warn!(
                    "closing the connection from {peer}: {}",
                    shown(&error.to_string(), 256)
                );
                break;
            }
        };
        drop(text);
        let kind = packet.kind();
        if kind == RequestKind::InvalidId {
            tracing::warn!(
                "skipping a message from {peer} whose id is neither a number nor a short text"
            );
            continue;
        }
        if control
            .run(answers_below(&mut waiting, limits.answers_pause))
            .await
            .is_none()
        {
            break;
        }
        let message = Message {
            packet,
            context_peer: peer,
            router: router.clone(),
            answers: answers.clone(),
            limit: limits.message_size,
        };
        tokio::spawn(async move {
            // Held until the answer is queued (rule TS3).
            let _held = (slot, text_permits);
            message.run(kind).await;
        });
    }
}

/// One message and what it needs to be handled and answered.
struct Message {
    packet: RequestPacket,
    context_peer: SocketAddr,
    router: MessageRouter,
    answers: Answers,
    limit: usize,
}

impl Message {
    /// Runs the handlers. A request queues its answer; an event has none.
    async fn run(self, kind: RequestKind) {
        let Self {
            packet,
            context_peer,
            router,
            answers,
            limit,
        } = self;
        let RequestPacket {
            pattern, data, id, ..
        } = packet;
        let context = TcpContext::new(pattern_text(&pattern), context_peer);
        if kind == RequestKind::Event {
            router.event(&pattern, data, context).await;
            return;
        }
        let result = router.request(&pattern, data, context).await;
        if let Some(frame) = answer_frame(id, result, limit) {
            answers.queue(frame);
        }
    }
}

/// Returns the pattern as text for `TcpContext`: a text itself, JSON text for anything else.
fn pattern_text(pattern: &Value) -> Arc<str> {
    match pattern {
        Value::String(text) => Arc::from(text.as_str()),
        other => Arc::from(other.to_string()),
    }
}

/// Writes the answer to a request as a frame. An answer above the limit, or one that cannot be written, is replaced
/// by the error of rule RX2 and logged (rule TS5). Returns `None` only when even that cannot be written.
fn answer_frame(id: Option<Value>, result: Result<Value, Value>, limit: usize) -> Option<Vec<u8>> {
    let packet = match result {
        Ok(response) => ResponsePacket::success(id.clone(), response),
        Err(error) => ResponsePacket::failure(id.clone(), error),
    };
    let written = packet
        .to_text()
        .map_err(|error| error.to_string())
        .and_then(|text| encode_frame(&text, limit).map_err(|error| error.to_string()));
    match written {
        Ok(frame) => Some(frame),
        Err(reason) => {
            tracing::error!(
                "the answer cannot be sent, the caller gets an error instead: {reason}"
            );
            let error = json!({ "status": "error", "message": INTERNAL_ERROR });
            let text = ResponsePacket::failure(id, error).to_text().ok()?;
            // The limit is for what the caller sends and receives by choice; this one is a few bytes.
            encode_frame(&text, usize::MAX).ok()
        }
    }
}

/// Writes the answers in the order they arrive. A peer that takes nothing for 30 seconds, whose connection fails, or
/// that is marked as gone, gets nothing more; the queue is still emptied, so that handlers never wait for it. At the
/// end it shuts down its side, which the peer sees as the end of the answers.
async fn write_answers<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut queue: mpsc::UnboundedReceiver<Vec<u8>>,
    backlog: Arc<watch::Sender<Backlog>>,
) {
    let mut gone = backlog.subscribe();
    let mut healthy = true;
    while let Some(frame) = queue.recv().await {
        if healthy {
            healthy = tokio::select! {
                biased;
                () = peer_gone(&mut gone) => false,
                written = write_all_steady(&mut writer, &frame) => match written {
                    Ok(()) => true,
                    Err(error) => {
                        match error {
                            WriteError::Stalled => tracing::warn!(
                                "a peer takes no answers for 30 seconds and is treated as gone"
                            ),
                            WriteError::Io(_) => tracing::debug!(
                                "an answer cannot be written, the peer is treated as gone: {error}"
                            ),
                        }
                        backlog.send_modify(|state| state.gone = true);
                        false
                    }
                },
            };
        }
        backlog.send_modify(|state| state.unsent = state.unsent.saturating_sub(frame.len()));
    }
    if healthy && !backlog.borrow().gone {
        let _ = timeout(WRITE_STALL_TIMEOUT, writer.shutdown()).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, DuplexStream, ReadHalf, WriteHalf},
        net::{TcpSocket, TcpStream},
        task::JoinHandle,
        time::Instant,
    };

    use super::*;
    use crate::testing::{gated_running, release, router_of_service, take_log, tcp_service};

    /// The client end of a connection served in the background.
    struct Wire {
        reader: FrameReader<ReadHalf<DuplexStream>>,
        writer: WriteHalf<DuplexStream>,
        task: JoinHandle<()>,
    }

    /// Serves one connection over memory, with the given limits and stop signal.
    fn wire(
        router: MessageRouter,
        limits: Limits,
        stopped: watch::Receiver<bool>,
        buffer: usize,
    ) -> Wire {
        let (client, server) = tokio::io::duplex(buffer);
        let peer = SocketAddr::from(([127, 0, 0, 1], 4000));
        let task = tokio::spawn(serve_connection(server, peer, router, limits, stopped));
        let (read, writer) = tokio::io::split(client);
        Wire {
            reader: FrameReader::new(read, usize::MAX),
            writer,
            task,
        }
    }

    /// The limits most tests use.
    const LIMITS: Limits = Limits {
        message_size: 16 * 1024 * 1024,
        concurrent_messages: 1000,
        answers_pause: ANSWERS_PAUSE,
        answers_drop: ANSWERS_DROP,
    };

    /// Serves a connection with default limits and a stop signal that never comes. Returns its sender too.
    async fn connected() -> (Wire, watch::Sender<bool>, crate::testing::Running) {
        let (router, running) = router_of_service().await;
        let (stop, stopped) = watch::channel(false);
        (wire(router, LIMITS, stopped, 1 << 20), stop, running)
    }

    /// Writes a frame, the way a NestJS client would.
    fn frame(text: &str) -> Vec<u8> {
        encode_frame(text, usize::MAX).unwrap()
    }

    /// Returns the frame of a request.
    fn request(id: Value, pattern: &str, data: Value) -> Vec<u8> {
        frame(&json!({"pattern": pattern, "data": data, "id": id}).to_string())
    }

    impl Wire {
        /// Writes bytes to the server.
        async fn write(&mut self, bytes: &[u8]) {
            self.writer.write_all(bytes).await.unwrap();
        }

        /// Reads the next frame as JSON, `None` when the server closed the connection. Fails after an hour of
        /// (virtual) time.
        async fn next(&mut self) -> Option<Value> {
            let text = timeout(Duration::from_secs(3600), self.reader.next())
                .await
                .expect("no frame and no end of the connection")
                .unwrap()?;
            Some(serde_json::from_str(&text).unwrap())
        }
    }

    /// Lets the tasks of the test run for a moment.
    async fn settle() {
        sleep(Duration::from_millis(10)).await;
    }

    /// TS9: half a frame and then silence closes the connection after 30 seconds; no data at all never does.
    #[tokio::test(start_paused = true)]
    async fn ts9_a_silence_inside_a_frame_closes_after_30_seconds() {
        let (mut wire, _stop, running) = connected().await;
        let begun = Instant::now();
        wire.write(b"40#{\"pattern\"").await;
        assert_eq!(wire.next().await, None);
        let waited = begun.elapsed();
        assert!(
            waited >= Duration::from_secs(30) && waited < Duration::from_secs(31),
            "{waited:?}"
        );
        running.stop().await.unwrap();
    }

    /// TS9: an idle connection between frames stays open however long, and still works.
    #[tokio::test(start_paused = true)]
    async fn ts9_a_idle_connection_is_never_closed() {
        let (mut wire, _stop, running) = connected().await;
        let silent = timeout(Duration::from_secs(86_400), wire.reader.next()).await;
        assert!(silent.is_err());
        wire.write(&request(json!("1"), "echo", json!(5))).await;
        assert_eq!(
            wire.next().await,
            Some(json!({"id": "1", "response": 5, "isDisposed": true}))
        );
        running.stop().await.unwrap();
    }

    /// TS9: a frame that trickles in is closed 300 seconds after its first byte, however steadily it arrives.
    #[tokio::test(start_paused = true)]
    async fn ts9_a_a_trickling_frame_is_closed_after_300_seconds() {
        let (mut wire, _stop, running) = connected().await;
        let begun = Instant::now();
        wire.write(b"100000#").await;
        let mut writer = wire.writer;
        let feeder = async {
            loop {
                sleep(Duration::from_secs(20)).await;
                if writer.write_all(b"a").await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            closed = wire.reader.next() => assert!(matches!(closed, Ok(None))),
            () = feeder => {}
        }
        let waited = begun.elapsed();
        assert!(
            waited >= Duration::from_secs(300) && waited < Duration::from_secs(301),
            "{waited:?}"
        );
        running.stop().await.unwrap();
    }

    /// TS3, TS9: time in which the server has stopped reading does not count towards the limits of a frame.
    #[tokio::test(start_paused = true)]
    async fn ts3_time_without_reading_is_not_counted() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            concurrent_messages: 1,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1 << 20);
        wire.write(&request(json!("a"), "gated", json!("first")))
            .await;
        let second = request(json!("b"), "echo", json!("second"));
        let (head, tail) = second.split_at(10);
        wire.write(head).await;
        // The server is at its limit: it reads nothing, so ten minutes of silence are not a stalled frame.
        sleep(Duration::from_secs(600)).await;
        release(1);
        assert_eq!(
            wire.next().await,
            Some(json!({"id": "a", "response": "first", "isDisposed": true}))
        );
        wire.write(tail).await;
        assert_eq!(
            wire.next().await,
            Some(json!({"id": "b", "response": "second", "isDisposed": true}))
        );
        running.stop().await.unwrap();
    }

    /// TS3-a: at most `concurrent_messages` run at once, all are answered after the release.
    #[tokio::test(start_paused = true)]
    async fn ts3_a_concurrency_is_limited() {
        let (router, running_app) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            concurrent_messages: 2,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1 << 20);
        for id in 1..=4 {
            wire.write(&request(json!(id), "gated", json!(id))).await;
        }
        settle().await;
        assert_eq!(gated_running(), (2, 2));
        release(4);
        let mut answered = Vec::new();
        for _ in 0..4 {
            let answer = wire.next().await.unwrap();
            answered.push(answer["id"].as_i64().unwrap());
        }
        answered.sort_unstable();
        assert_eq!(answered, [1, 2, 3, 4]);
        assert_eq!(gated_running(), (0, 2));
        running_app.stop().await.unwrap();
    }

    /// TS4-a: answers come in the order handlers finish, each with its own id.
    #[tokio::test(start_paused = true)]
    async fn ts4_a_a_fast_answer_overtakes_a_slow_one() {
        let (mut wire, _stop, running) = connected().await;
        wire.write(&request(json!("slow"), "gated", json!(1))).await;
        wire.write(&request(json!("fast"), "echo", json!(2))).await;
        assert_eq!(wire.next().await.unwrap()["id"], "fast");
        release(1);
        assert_eq!(wire.next().await.unwrap()["id"], "slow");
        running.stop().await.unwrap();
    }

    /// TS4-b: a client that leaves does not stop the handler.
    #[tokio::test(start_paused = true)]
    async fn ts4_b_a_handler_outlives_its_client() {
        let (mut wire, _stop, running) = connected().await;
        wire.write(&request(json!(1), "gated", json!(1))).await;
        settle().await;
        let task = wire.task;
        drop(wire.writer);
        drop(wire.reader);
        settle().await;
        assert_eq!(gated_running(), (1, 1));
        release(1);
        timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(gated_running(), (0, 1));
        running.stop().await.unwrap();
    }

    /// TS4: a peer that takes no answer for 30 seconds is treated as gone, the connection ends and handlers are not
    /// held up.
    #[tokio::test(start_paused = true)]
    async fn ts4_a_peer_that_takes_no_answers_is_dropped_after_30_seconds() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let mut wire = wire(router, LIMITS, stopped, 16);
        let begun = Instant::now();
        wire.write(&request(json!(1), "big", json!(1000))).await;
        timeout(Duration::from_secs(60), wire.task)
            .await
            .unwrap()
            .unwrap();
        let waited = begun.elapsed();
        assert!(
            waited >= Duration::from_secs(30) && waited < Duration::from_secs(31),
            "{waited:?}"
        );
        running.stop().await.unwrap();
    }

    /// TS1-a, TS1-d: a malformed frame closes the connection without an answer.
    #[tokio::test(start_paused = true)]
    async fn ts1_malformed_frames_close_the_connection() {
        let nested = format!("{}1{}", "[".repeat(200), "]".repeat(200));
        let deep = frame(&format!(r#"{{"pattern":"echo","data":{nested},"id":"1"}}"#));
        let bad: Vec<&[u8]> = vec![
            b"abc#{}",
            b"#{}",
            b"-1#",
            b"+5#",
            b" 5#",
            b"99999999999999999999#",
            b"123456789012",
            b"2#[]",
            b"1#5",
            b"0#",
            b"3#\xff\xfe\xfd",
            b"1#\xf0\x9f\x98\x80",
            &deep,
        ];
        for bytes in bad {
            let (mut wire, _stop, running) = connected().await;
            wire.write(bytes).await;
            assert_eq!(wire.next().await, None, "{bytes:?}");
            running.stop().await.unwrap();
        }
    }

    /// TS1-e: a slow request is still answered when a malformed frame follows, and then the connection closes.
    #[tokio::test(start_paused = true)]
    async fn ts1_e_running_messages_are_answered_before_the_close() {
        let (mut wire, _stop, running) = connected().await;
        wire.write(&request(json!("slow"), "gated", json!(1))).await;
        wire.write(b"abc#").await;
        settle().await;
        release(1);
        assert_eq!(wire.next().await.unwrap()["id"], "slow");
        assert_eq!(wire.next().await, None);
        running.stop().await.unwrap();
    }

    /// WF4-b: an invalid id is skipped, and the next request is answered.
    #[tokio::test(start_paused = true)]
    async fn wf4_b_invalid_ids_are_skipped() {
        let (mut wire, _stop, running) = connected().await;
        for id in [json!({}), json!("i".repeat(257)), json!(true), json!([1])] {
            wire.write(&request(id, "echo", json!(1))).await;
        }
        wire.write(&request(json!(7), "echo", json!("ok"))).await;
        assert_eq!(
            wire.next().await,
            Some(json!({"id": 7, "response": "ok", "isDisposed": true}))
        );
        // WF4-a: 256 characters, a text and a null id (which makes an event).
        let longest = "i".repeat(256);
        wire.write(&request(json!(longest), "echo", json!(1))).await;
        assert_eq!(wire.next().await.unwrap()["id"], json!(longest));
        wire.write(&request(Value::Null, "seen", json!({"id": 1})))
            .await;
        wire.write(&request(json!("z"), "echo", json!(2))).await;
        assert_eq!(wire.next().await.unwrap()["id"], "z");
        assert_eq!(take_log(), ["seen 1"]);
        running.stop().await.unwrap();
    }

    /// EP2-a: an event is not answered; the only answer is that of the request after it.
    #[tokio::test(start_paused = true)]
    async fn ep2_a_events_have_no_answer() {
        let (mut wire, _stop, running) = connected().await;
        wire.write(&frame(r#"{"pattern":"seen","data":{"id":9}}"#))
            .await;
        wire.write(&request(json!("r"), "echo", json!(1))).await;
        assert_eq!(wire.next().await.unwrap()["id"], "r");
        assert_eq!(take_log(), ["seen 9"]);
        running.stop().await.unwrap();
    }

    /// TS5: an answer above the limit is replaced by the error of RX2, and the connection still works.
    #[tokio::test(start_paused = true)]
    async fn ts5_a_large_answer_becomes_an_error() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            message_size: 1024,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1 << 20);
        wire.write(&request(json!(1), "big", json!(2000))).await;
        assert_eq!(
            wire.next().await,
            Some(json!({
                "id": 1,
                "err": {"status": "error", "message": "Internal server error"},
                "isDisposed": true
            }))
        );
        wire.write(&request(json!(2), "big", json!(10))).await;
        assert_eq!(wire.next().await.unwrap()["response"], "xxxxxxxxxx");
        running.stop().await.unwrap();
    }

    /// TS1-b: a length above the limit closes the connection before the body is sent.
    #[tokio::test(start_paused = true)]
    async fn ts1_b_an_announced_length_above_the_limit_closes() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            message_size: 1024,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1 << 20);
        wire.write(b"5000#").await;
        assert_eq!(wire.next().await, None);
        running.stop().await.unwrap();
    }

    /// TS7: on a stop request idle and half-sent connections end at once, and a running request is answered first.
    #[tokio::test(start_paused = true)]
    async fn ts7_a_stop_finishes_running_messages_only() {
        let (router, running) = router_of_service().await;
        let (stop, stopped) = watch::channel(false);
        let mut busy = wire(router.clone(), LIMITS, stopped.clone(), 1 << 20);
        let mut idle = wire(router.clone(), LIMITS, stopped.clone(), 1 << 20);
        let mut half = wire(router, LIMITS, stopped, 1 << 20);
        busy.write(&request(json!("r"), "gated", json!(1))).await;
        half.write(b"40#{\"pattern\"").await;
        settle().await;
        stop.send_replace(true);
        assert_eq!(idle.next().await, None);
        assert_eq!(half.next().await, None);
        // The busy connection waits for its handler, and answers.
        assert!(
            timeout(Duration::from_secs(60), &mut busy.task)
                .await
                .is_err()
        );
        release(1);
        assert_eq!(busy.next().await.unwrap()["id"], "r");
        assert_eq!(busy.next().await, None);
        running.stop().await.unwrap();
    }

    /// MP5-e: the handler gets the pattern and the peer.
    #[tokio::test(start_paused = true)]
    async fn the_context_reaches_the_handler() {
        let (mut wire, _stop, running) = connected().await;
        wire.write(&request(json!(1), "ctx", Value::Null)).await;
        let answer = wire.next().await.unwrap();
        assert_eq!(
            answer["response"],
            json!({"pattern": "ctx", "peer": "127.0.0.1:4000"})
        );
        assert_eq!(&*pattern_text(&json!({"cmd": "sum"})), r#"{"cmd":"sum"}"#);
        running.stop().await.unwrap();
    }

    /// TS7, TS8, TS3-b over real sockets: `listen` returns after the answer of a running request, without waiting for
    /// an idle connection or one that sent half a frame; a limit of 0 works like 1.
    #[tokio::test]
    async fn ts7_a_shutdown_over_tcp() {
        let (address, app) = tcp_service(|server| server.max_concurrent_messages(0)).await;
        let mut busy = TcpStream::connect(address).await.unwrap();
        let _idle = TcpStream::connect(address).await.unwrap();
        let mut half = TcpStream::connect(address).await.unwrap();
        half.write_all(b"40#{\"pat").await.unwrap();
        busy.write_all(&request(json!("r"), "gated", json!(1)))
            .await
            .unwrap();
        busy.write_all(&request(json!("s"), "echo", json!(2)))
            .await
            .unwrap();
        while gated_running().0 == 0 {
            sleep(Duration::from_millis(5)).await;
        }
        let handle = app.handle.clone();
        let stopping = tokio::spawn(app.stop());
        sleep(Duration::from_millis(50)).await;
        assert!(
            !stopping.is_finished(),
            "the running request was not waited for"
        );
        release(1);
        let result = timeout(Duration::from_secs(5), stopping)
            .await
            .unwrap()
            .unwrap();
        result.unwrap();
        let mut reader = FrameReader::new(&mut busy, usize::MAX);
        let text = reader.next().await.unwrap().unwrap();
        assert!(text.contains(r#""id":"r""#), "{text}");
        // The second request was never read: the limit is one, and it was waiting behind the first.
        let end = reader.next().await;
        assert!(matches!(end, Ok(None)), "{end:?}");
        drop(handle);
    }

    /// M1: a peer that reads slowly but steadily, far longer than 30 seconds in all, gets its whole answer.
    #[tokio::test(start_paused = true)]
    async fn m1_a_slow_but_steady_reader_keeps_its_answer() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let mut wire = wire(router, LIMITS, stopped, 16);
        let begun = Instant::now();
        wire.write(&request(json!(1), "big", json!(1000))).await;
        let mut received = Vec::new();
        let mut chunk = [0_u8; 16];
        while !received.ends_with(b"true}") {
            sleep(Duration::from_secs(10)).await;
            let read = wire.reader.stream_mut().read(&mut chunk).await.unwrap();
            assert!(read > 0, "the server cut a slow reader");
            received.extend_from_slice(&chunk[..read]);
        }
        assert!(begun.elapsed() > Duration::from_secs(300));
        let text = String::from_utf8(received).unwrap();
        assert!(text.contains(&"x".repeat(1000)), "{text}");
        running.stop().await.unwrap();
    }

    /// S1: the text of running messages is limited to four times the size of a message, and all are answered.
    #[tokio::test(start_paused = true)]
    async fn s1_running_text_is_limited_to_four_messages() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            message_size: 2000,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1 << 20);
        for id in 1..=6 {
            wire.write(&request(json!(id), "gated", json!("x".repeat(1800))))
                .await;
        }
        settle().await;
        assert_eq!(gated_running(), (4, 4));
        release(6);
        for _ in 0..6 {
            assert_eq!(wire.next().await.unwrap()["response"], "x".repeat(1800));
        }
        assert_eq!(gated_running(), (0, 4));
        running.stop().await.unwrap();
    }

    /// S1: the number of messages, the budget of text and the pause for answers together never deadlock.
    #[tokio::test(start_paused = true)]
    async fn s1_the_three_limits_do_not_deadlock() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            message_size: 1000,
            concurrent_messages: 2,
            answers_pause: 1000,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 64);
        let sender = async {
            for id in 0..30 {
                wire.writer
                    .write_all(&request(json!(id), "echo", json!("y".repeat(700))))
                    .await
                    .unwrap();
            }
        };
        let receiver = async {
            for _ in 0..30 {
                let answer = wire.reader.next().await.unwrap().unwrap();
                assert!(answer.contains("yyyy"));
                sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(Duration::from_secs(600), async {
            tokio::join!(sender, receiver)
        })
        .await
        .unwrap();
        running.stop().await.unwrap();
    }

    /// The budget of text always lets one message through, whatever the limit.
    #[test]
    fn the_text_budget_fits_any_limit() {
        for size in [0, 1, 1000, 16 << 20, usize::MAX / 2, usize::MAX] {
            let budget = TextBudget::new(size);
            assert!(budget.capacity >= 1);
            assert!(budget.permits_for(0) >= 1);
            assert!(budget.permits_for(size) <= budget.capacity);
            assert!(budget.permits_for(usize::MAX) <= budget.capacity);
        }
        let exact = TextBudget::new(2000);
        assert_eq!((exact.unit, exact.capacity), (1, 8000));
        assert_eq!(exact.permits_for(1840), 1840);
    }

    /// M2: no message is started while more than 1 MiB of answers wait; it starts once they are written.
    #[tokio::test(start_paused = true)]
    async fn m2_no_message_starts_while_answers_wait() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let mut wire = wire(router, LIMITS, stopped, 1024);
        wire.write(&request(json!(1), "big", json!(1_500_000)))
            .await;
        // The answer is queued, and the peer does not read it.
        settle().await;
        wire.write(&frame(r#"{"pattern":"seen","data":{"id":9}}"#))
            .await;
        settle().await;
        let started = take_log();
        assert!(started.is_empty(), "a message started: {started:?}");
        assert_eq!(wire.next().await.unwrap()["id"], 1);
        settle().await;
        assert_eq!(take_log(), ["seen 9"]);
        running.stop().await.unwrap();
    }

    /// M2: a peer for which more than the limit of answers wait is dropped at once, not after 30 seconds. Handlers
    /// still run to their end.
    #[tokio::test(start_paused = true)]
    async fn m2_a_peer_with_too_many_answers_is_dropped() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            answers_drop: 3 << 20,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1024);
        for id in 1..=5 {
            wire.write(&request(json!(id), "gated", json!("z".repeat(1_200_000))))
                .await;
        }
        settle().await;
        assert_eq!(gated_running().0, 5);
        let begun = Instant::now();
        release(5);
        timeout(Duration::from_secs(20), wire.task)
            .await
            .unwrap()
            .unwrap();
        assert!(
            begun.elapsed() < Duration::from_secs(1),
            "{:?}",
            begun.elapsed()
        );
        assert_eq!(gated_running().0, 0);
        running.stop().await.unwrap();
    }

    /// M2: one answer alone is never too much, however small the limit.
    #[tokio::test(start_paused = true)]
    async fn m2_one_answer_alone_is_allowed() {
        let (router, running) = router_of_service().await;
        let (_stop, stopped) = watch::channel(false);
        let limits = Limits {
            answers_drop: 100,
            ..LIMITS
        };
        let mut wire = wire(router, limits, stopped, 1 << 20);
        wire.write(&request(json!(1), "big", json!(5000))).await;
        assert_eq!(wire.next().await.unwrap()["response"], "x".repeat(5000));
        running.stop().await.unwrap();
    }

    /// M3: a limit of `usize::MAX` for messages and for their size works as no limit instead of panicking.
    #[tokio::test]
    async fn m3_huge_limits_do_not_panic() {
        let (address, app) = tcp_service(|server| {
            server
                .max_concurrent_messages(usize::MAX)
                .max_message_size(usize::MAX)
        })
        .await;
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(&request(json!("r"), "echo", json!(3)))
            .await
            .unwrap();
        let mut reader = FrameReader::new(&mut stream, usize::MAX);
        let text = timeout(Duration::from_secs(5), reader.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(text.contains(r#""response":3"#), "{text}");
        drop(reader);
        drop(stream);
        app.stop().await.unwrap();
    }

    /// M3: a connection task that panicked is logged.
    #[tokio::test]
    async fn m3_a_panicked_connection_task_is_logged() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let panicked = tokio::spawn(async { panic!("boom") }).await;
        log_ended(panicked);
        log_ended(Ok(()));
        let events = captured.events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].0, tracing::Level::ERROR);
        assert!(events[0].1.contains("panicked"));
    }

    /// Connections that a test prepared for `accept`, and then nothing for ever.
    struct Scripted(std::sync::Mutex<VecDeque<io::Result<(DuplexStream, SocketAddr)>>>);

    impl Accept for Scripted {
        type Stream = DuplexStream;

        /// Hands out the next prepared result, or waits for ever.
        async fn accept(&self) -> io::Result<(DuplexStream, SocketAddr)> {
            let next = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop_front();
            match next {
                Some(result) => result,
                None => std::future::pending().await,
            }
        }
    }

    /// Accepts after `failures`, answers one request and returns the time that took.
    async fn accept_after(failures: Vec<io::ErrorKind>) -> Duration {
        let (router, running) = router_of_service().await;
        let (client, server) = tokio::io::duplex(1 << 20);
        let peer = SocketAddr::from(([127, 0, 0, 1], 4000));
        let mut script: VecDeque<_> = failures
            .into_iter()
            .map(|kind| Err(io::Error::from(kind)))
            .collect();
        script.push_back(Ok((server, peer)));
        let (end, ended) = tokio::sync::oneshot::channel::<()>();
        let shutdown: BoxFuture<'static, ()> = Box::pin(async move {
            let _ = ended.await;
        });
        let begun = Instant::now();
        let accepting = tokio::spawn(accept_connections(
            Scripted(std::sync::Mutex::new(script)),
            router,
            shutdown,
            LIMITS,
        ));
        let (read, mut write) = tokio::io::split(client);
        write
            .write_all(&request(json!(1), "echo", json!(1)))
            .await
            .unwrap();
        let mut reader = FrameReader::new(read, usize::MAX);
        let answer = reader.next().await.unwrap().unwrap();
        assert!(answer.contains(r#""response":1"#));
        let waited = begun.elapsed();
        drop(write);
        let _ = end.send(());
        accepting.await.unwrap().unwrap();
        running.stop().await.unwrap();
        waited
    }

    /// M7: connections that were refused, aborted or reset are skipped at once; any other failure waits a second.
    #[tokio::test(start_paused = true)]
    async fn m7_a_failure_of_one_peer_is_not_paused() {
        let lost = vec![
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::ConnectionRefused,
        ];
        assert_eq!(accept_after(lost).await, Duration::ZERO);
        let waited = accept_after(vec![io::ErrorKind::Other]).await;
        assert!(waited >= ACCEPT_RETRY && waited < Duration::from_secs(2));
        assert!(concerns_one_peer(&io::ErrorKind::ConnectionReset.into()));
        assert!(!concerns_one_peer(&io::ErrorKind::OutOfMemory.into()));
    }

    /// S6: after the last answer a peer that does not close costs one second at most.
    #[tokio::test(start_paused = true)]
    async fn s6_a_peer_that_does_not_close_costs_one_second() {
        let (mut wire, _stop, running) = connected().await;
        let begun = Instant::now();
        wire.write(b"abc#").await;
        assert_eq!(wire.next().await, None);
        timeout(Duration::from_secs(60), wire.task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(begun.elapsed(), LINGER);
        running.stop().await.unwrap();
    }

    /// S6: a peer that closes after it has seen the end of the answers ends the connection at once.
    #[tokio::test(start_paused = true)]
    async fn s6_a_peer_that_closes_ends_the_connection_at_once() {
        let (mut wire, stop, running) = connected().await;
        let begun = Instant::now();
        stop.send_replace(true);
        assert_eq!(wire.next().await, None);
        drop((wire.writer, wire.reader));
        timeout(Duration::from_secs(60), wire.task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(begun.elapsed(), Duration::ZERO);
        running.stop().await.unwrap();
    }

    /// S6 over TCP: the server stops while the client keeps sending, and the client still receives the whole of a
    /// large answer and the end of the connection, not a reset.
    #[tokio::test]
    async fn s6_the_answer_survives_a_stop_while_the_peer_sends() {
        for _ in 0..4 {
            let (address, app) = tcp_service(|server| server).await;
            let socket = TcpSocket::new_v4().unwrap();
            socket.set_recv_buffer_size(32 * 1024).unwrap();
            let stream = socket.connect(address).await.unwrap();
            let (mut read, mut write) = stream.into_split();
            write
                .write_all(&request(json!(1), "big", json!(1_500_000)))
                .await
                .unwrap();
            let event = frame(r#"{"pattern":"seen","data":{"id":1}}"#);
            let feeder = tokio::spawn(async move {
                while write.write_all(&event).await.is_ok() {
                    sleep(Duration::from_micros(200)).await;
                }
            });
            // The first bytes of the answer prove that the request was handled, whatever the load.
            let mut chunk = vec![0_u8; 65536];
            let mut received = timeout(Duration::from_secs(10), read.read(&mut chunk))
                .await
                .unwrap()
                .unwrap();
            let handle = app.handle.clone();
            handle.shutdown();
            // The client reads late: the answer is still on its way when the server has nothing more to write.
            sleep(Duration::from_millis(100)).await;
            let end = loop {
                match timeout(Duration::from_secs(5), read.read(&mut chunk)).await {
                    Ok(Ok(0)) => break "end".to_owned(),
                    Ok(Ok(count)) => received += count,
                    Ok(Err(error)) => break error.to_string(),
                    Err(_) => break "timeout".to_owned(),
                }
            };
            feeder.abort();
            assert!(received > 1_500_000, "{received} bytes, then {end}");
            assert_eq!(end, "end");
            drop(read);
            timeout(Duration::from_secs(5), app.task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        }
    }

    /// An aborted connection task takes its writer with it: the peer sees the end although a handler still runs.
    #[tokio::test(start_paused = true)]
    async fn an_aborted_connection_leaves_no_writer() {
        let (mut wire, _stop, running) = connected().await;
        wire.write(&request(json!(1), "gated", json!(1))).await;
        settle().await;
        wire.task.abort();
        assert_eq!(wire.next().await, None);
        release(1);
        running.stop().await.unwrap();
    }

    /// Text from a peer is cut in the log of a malformed packet.
    #[tokio::test(start_paused = true)]
    async fn a_malformed_packet_is_logged_cut() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let (mut wire, _stop, running) = connected().await;
        wire.write(&frame(&format!(r#"{{"id":"{}"#, "A".repeat(100_000))))
            .await;
        assert_eq!(wire.next().await, None);
        let events = captured.events();
        assert!(
            events.iter().all(|(_, text)| text.len() < 2000),
            "{events:?}"
        );
        assert!(!events.is_empty());
        running.stop().await.unwrap();
    }
}

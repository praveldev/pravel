//! Tests of the accept loop over real TCP, with short real timeouts.

use std::{
    cell::Cell,
    sync::{
        Arc, Once,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    body::{Body, Bytes},
    extract::Request,
    response::Response,
    routing::{MethodRouter, get},
};
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, timeout},
};

use super::*;

/// The size of the answer of `/big`: one chunk, which hyper buffers at once.
const BIG: usize = 8 * 1024 * 1024;

/// How long a handler of `/slow` takes.
const SLOW: Duration = Duration::from_millis(300);

/// How many requests reached a handler, and how many of the slow ones ran to their end.
#[derive(Clone, Default)]
struct Counters {
    /// Requests that reached any handler.
    hits: Arc<AtomicUsize>,
    /// Slow requests that ran to their end.
    finished: Arc<AtomicUsize>,
}

/// A server under test.
struct Started {
    /// Where it listens.
    address: SocketAddr,
    /// Asks the server to stop.
    stop: oneshot::Sender<()>,
    /// The serving task.
    task: JoinHandle<io::Result<()>>,
}

/// Builds a route that counts a hit and then runs `body`.
fn counted(counters: &Counters, body: &'static str, delay: Duration) -> MethodRouter {
    let counters = counters.clone();
    get(move || {
        let counters = counters.clone();
        async move {
            counters.hits.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(delay).await;
            if delay > Duration::ZERO {
                counters.finished.fetch_add(1, Ordering::SeqCst);
            }
            body
        }
    })
}

/// Builds the router of the tests: `/hit`, `/slow`, `/stream`, `/peer`, `/up` and `/hold`.
fn router(counters: &Counters) -> Router {
    let peer = get(|request: Request| async move {
        let peer = request.extensions().get::<SocketAddr>();
        peer.map(ToString::to_string).unwrap_or_default()
    });
    let upgrade = get(|mut request: Request| async move {
        let on_upgrade = hyper::upgrade::on(&mut request);
        tokio::spawn(async move {
            if let Ok(upgraded) = on_upgrade.await {
                let mut io = TokioIo::new(upgraded);
                let _ = io.write_all(b"pong").await;
                let _ = io.shutdown().await;
            }
        });
        let mut response = Response::new(Body::empty());
        *response.status_mut() = hyper::StatusCode::SWITCHING_PROTOCOLS;
        let headers = response.headers_mut();
        headers.insert(
            "connection",
            hyper::header::HeaderValue::from_static("upgrade"),
        );
        headers.insert("upgrade", hyper::header::HeaderValue::from_static("test"));
        response
    });
    let hold = get(|mut request: Request| async move {
        let on_upgrade = hyper::upgrade::on(&mut request);
        tokio::spawn(async move {
            if let Ok(upgraded) = on_upgrade.await {
                let (mut read, mut write) = tokio::io::split(TokioIo::new(upgraded));
                let _ = tokio::io::copy(&mut read, &mut write).await;
            }
        });
        let mut response = Response::new(Body::empty());
        *response.status_mut() = hyper::StatusCode::SWITCHING_PROTOCOLS;
        let headers = response.headers_mut();
        headers.insert(
            "connection",
            hyper::header::HeaderValue::from_static("upgrade"),
        );
        headers.insert("upgrade", hyper::header::HeaderValue::from_static("test"));
        response
    });
    let stream = get(|| async {
        let (mut sender, channel) = http_body_util::channel::Channel::<Bytes>::new(1);
        tokio::spawn(async move {
            for part in ["aa", "bb", "cc", "dd"] {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if sender.send_data(Bytes::from(part)).await.is_err() {
                    return;
                }
            }
        });
        Body::new(channel)
    });
    Router::new()
        .route("/stream", stream)
        .route("/big", get(|| async { "x".repeat(BIG) }))
        .route("/hit", counted(counters, "ok", Duration::ZERO))
        .route("/slow", counted(counters, "slow", SLOW))
        .route("/peer", peer)
        .route("/up", upgrade)
        .route("/hold", hold)
}

/// Starts the server on a free port with the given header timeout.
async fn start(counters: &Counters, header_read_timeout: Option<Duration>) -> Started {
    start_limited(counters, header_read_timeout, None).await
}

/// Starts the server like `start`, with a limit on connections.
async fn start_limited(
    counters: &Counters,
    header_read_timeout: Option<Duration>,
    max_connections: Option<usize>,
) -> Started {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let mut options = ServeOptions::default();
    options.header_read_timeout = header_read_timeout;
    options.max_connections = max_connections;
    let shutdown: BoxFuture<'static, ()> = Box::pin(async move {
        let _ = stopped.await;
    });
    let task = tokio::spawn(serve(router(counters), listener, options, shutdown));
    Started {
        address,
        stop,
        task,
    }
}

/// Reads until `needle` has arrived, the stream has ended or `limit` has passed. Returns what was read and whether
/// the stream ended.
async fn read_until(stream: &mut TcpStream, needle: &str, limit: Duration) -> (String, bool) {
    let deadline = Instant::now() + limit;
    let mut text = String::new();
    let mut chunk = [0_u8; 1024];
    while !text.contains(needle) {
        match tokio::time::timeout_at(deadline, stream.read(&mut chunk)).await {
            Ok(Ok(count)) if count > 0 => {
                text.push_str(&String::from_utf8_lossy(
                    chunk.get(..count).unwrap_or_default(),
                ));
            }
            Ok(_) => return (text, true),
            Err(_) => return (text, false),
        }
    }
    (text, false)
}

/// Reads until the stream ends or `limit` has passed. Returns what was read and whether the stream ended.
async fn read_to_end(stream: &mut TcpStream, limit: Duration) -> (String, bool) {
    read_until(stream, "\u{0}never", limit).await
}

/// Sends a complete keep-alive request.
async fn send(stream: &mut TcpStream, path: &str) {
    let request = format!("GET {path} HTTP/1.1\r\nhost: x\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
}

/// Connects and sends the first half of a request head.
async fn half_head(address: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET /hit HTTP/1.1\r\nhost: x\r\n")
        .await
        .unwrap();
    stream
}

/// Asks the server to stop and waits for it, for at most half a second.
async fn stop_and_wait(started: Started) {
    let _ = started.stop.send(());
    let ended = timeout(Duration::from_millis(500), started.task).await;
    assert!(ended.unwrap().unwrap().is_ok());
}

/// Rule 1: a connection that sends half a head is closed when the timeout ends, and no handler runs.
#[tokio::test]
async fn half_a_head_is_closed_at_the_timeout() {
    let counters = Counters::default();
    let started = start(&counters, Some(Duration::from_millis(100))).await;
    let mut stream = half_head(started.address).await;
    let begun = Instant::now();
    let (_, ended) = read_to_end(&mut stream, Duration::from_secs(1)).await;
    assert!(ended);
    assert!(begun.elapsed() >= Duration::from_millis(80));
    assert_eq!(counters.hits.load(Ordering::SeqCst), 0);
    stop_and_wait(started).await;
}

/// Rule 2: a request whose handler takes longer than the timeout is answered normally.
#[tokio::test]
async fn a_slow_handler_is_answered() {
    let counters = Counters::default();
    let started = start(&counters, Some(Duration::from_millis(100))).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/slow").await;
    let (text, _) = read_until(&mut stream, "slow", Duration::from_secs(1)).await;
    assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
    assert!(text.ends_with("slow"), "{text}");
    stop_and_wait(started).await;
}

/// Rule 3: a connection between two requests is closed after the timeout.
#[tokio::test]
async fn an_idle_connection_is_closed_at_the_timeout() {
    let counters = Counters::default();
    let started = start(&counters, Some(Duration::from_millis(150))).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/hit").await;
    let (text, _) = read_until(&mut stream, "ok", Duration::from_secs(1)).await;
    assert!(text.ends_with("ok"), "{text}");
    let begun = Instant::now();
    let (_, ended) = read_to_end(&mut stream, Duration::from_secs(1)).await;
    assert!(ended);
    assert!(begun.elapsed() >= Duration::from_millis(100));
    stop_and_wait(started).await;
}

/// Rule 4: with no timeout, half a head keeps the connection open.
#[tokio::test]
async fn without_a_timeout_half_a_head_stays_open() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = half_head(started.address).await;
    let (_, ended) = read_to_end(&mut stream, Duration::from_millis(400)).await;
    assert!(!ended);
    stop_and_wait(started).await;
}

/// Shutdown does not wait for half a head, and the client sees the connection end.
#[tokio::test]
async fn shutdown_closes_half_a_head_at_once() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = half_head(started.address).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let begun = Instant::now();
    let _ = started.stop.send(());
    let ended = timeout(Duration::from_millis(500), started.task).await;
    assert!(ended.unwrap().unwrap().is_ok());
    assert!(begun.elapsed() < Duration::from_millis(400));
    let (_, ended) = read_to_end(&mut stream, Duration::from_millis(500)).await;
    assert!(ended);
}

/// Shutdown closes a connection that is idle between two requests at once.
#[tokio::test]
async fn shutdown_closes_an_idle_connection_at_once() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/hit").await;
    let (text, _) = read_until(&mut stream, "ok", Duration::from_secs(1)).await;
    assert!(text.ends_with("ok"), "{text}");
    let _ = started.stop.send(());
    let (_, ended) = read_to_end(&mut stream, Duration::from_millis(500)).await;
    assert!(ended);
    assert!(started.task.await.unwrap().is_ok());
}

/// Shutdown lets a running request finish, then closes its connection.
#[tokio::test]
async fn shutdown_waits_for_a_running_request() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/slow").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = started.stop.send(());
    let (text, ended) = read_to_end(&mut stream, Duration::from_secs(1)).await;
    assert!(ended);
    assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
    assert!(text.ends_with("slow"), "{text}");
    assert!(started.task.await.unwrap().is_ok());
    assert_eq!(counters.finished.load(Ordering::SeqCst), 1);
}

/// Rule 5: a request runs to its end when its client leaves, and shutdown waits for it.
#[tokio::test]
async fn a_request_runs_to_its_end_when_the_client_leaves() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/slow").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(stream);
    let _ = started.stop.send(());
    assert!(started.task.await.unwrap().is_ok());
    assert_eq!(counters.finished.load(Ordering::SeqCst), 1);
}

/// The address of the client is in the extensions of the request.
#[tokio::test]
async fn the_client_address_is_in_the_extensions() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/peer").await;
    let local = stream.local_addr().unwrap().to_string();
    let (text, _) = read_until(&mut stream, &local, Duration::from_secs(1)).await;
    assert!(text.ends_with(&local), "{text}");
    stop_and_wait(started).await;
}

/// HTTP/1 upgrades keep working: the handler gets the connection after the 101 answer.
#[tokio::test]
async fn an_upgrade_hands_over_the_connection() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    let request = "GET /up HTTP/1.1\r\nhost: x\r\nconnection: upgrade\r\nupgrade: test\r\n\r\n";
    stream.write_all(request.as_bytes()).await.unwrap();
    let (text, _) = read_until(&mut stream, "pong", Duration::from_secs(1)).await;
    assert!(text.starts_with("HTTP/1.1 101"), "{text}");
    assert!(text.ends_with("pong"), "{text}");
    stop_and_wait(started).await;
}

/// Only errors that concern one peer are retried at once.
#[test]
fn only_errors_of_one_peer_are_skipped_without_a_pause() {
    assert!(concerns_one_peer(&io::ErrorKind::ConnectionReset.into()));
    assert!(concerns_one_peer(&io::ErrorKind::ConnectionAborted.into()));
    assert!(!concerns_one_peer(&io::ErrorKind::OutOfMemory.into()));
}

/// A client that sends one complete request and then half a head does not hold up the shutdown.
#[tokio::test]
async fn shutdown_closes_a_connection_with_a_second_half_head() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/hit").await;
    let (text, _) = read_until(&mut stream, "ok", Duration::from_secs(1)).await;
    assert!(text.ends_with("ok"), "{text}");
    stream
        .write_all(b"GET /hit HTTP/1.1\r\nhost: x\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let begun = Instant::now();
    let _ = started.stop.send(());
    let (_, ended) = read_to_end(&mut stream, Duration::from_millis(600)).await;
    assert!(ended);
    assert!(started.task.await.unwrap().is_ok());
    assert!(begun.elapsed() < Duration::from_millis(500));
    assert_eq!(counters.hits.load(Ordering::SeqCst), 1);
}

/// Half a head that arrives while a request runs is dropped after its response, within the grace period.
#[tokio::test]
async fn shutdown_closes_a_half_head_sent_during_a_request() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/slow").await;
    stream
        .write_all(b"GET /hit HTTP/1.1\r\nhost: x\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = started.stop.send(());
    let (text, ended) = read_to_end(&mut stream, Duration::from_millis(900)).await;
    assert!(ended, "{text}");
    assert!(text.ends_with("slow"), "{text}");
    assert!(started.task.await.unwrap().is_ok());
    assert_eq!(counters.hits.load(Ordering::SeqCst), 1);
}

/// A long streamed response that is still being sent is not cut by the shutdown.
#[tokio::test]
async fn shutdown_does_not_cut_a_streamed_response() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/stream").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = started.stop.send(());
    let (text, ended) = read_to_end(&mut stream, Duration::from_secs(1)).await;
    assert!(ended, "{text}");
    for part in ["aa", "bb", "cc", "dd"] {
        assert!(text.contains(part), "{text}");
    }
    assert!(text.ends_with("0\r\n\r\n"), "{text}");
    assert!(started.task.await.unwrap().is_ok());
}

/// An answer of one large chunk is delivered whole to a slow reader, after a stop: nothing but the shutdown timeout
/// of the application limits it.
#[tokio::test]
async fn shutdown_does_not_cut_an_answer_to_a_slow_reader() {
    let counters = Counters::default();
    let started = start(&counters, None).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/big").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = started.stop.send(());
    let mut total = 0;
    let mut chunk = vec![0_u8; 64 * 1024];
    loop {
        tokio::time::sleep(Duration::from_millis(2)).await;
        match stream.read(&mut chunk).await {
            Ok(count) if count > 0 => total += count,
            _ => break,
        }
    }
    assert!(total > BIG, "{total}");
    assert!(started.task.await.unwrap().is_ok());
}

/// A header timeout that cannot be added to the clock counts as none: hyper would panic on every connection.
#[tokio::test]
async fn a_huge_header_timeout_counts_as_none() {
    let counters = Counters::default();
    let started = start(&counters, Some(Duration::MAX)).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    send(&mut stream, "/hit").await;
    let (text, _) = read_until(&mut stream, "ok", Duration::from_secs(1)).await;
    assert!(text.ends_with("ok"), "{text}");
    assert!(!fits(Duration::MAX));
    assert!(fits(Duration::from_secs(60)));
    stop_and_wait(started).await;
}

/// How long a test waits for something that must happen; generous, for a loaded machine.
const PATIENCE: Duration = Duration::from_secs(10);

/// Connects, sends `GET /hit` and leaves the answer unread.
async fn ask(address: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    send(&mut stream, "/hit").await;
    stream
}

/// Waits for the answer to `GET /hit`.
async fn answered(stream: &mut TcpStream) {
    let (text, _) = read_until(stream, "ok", PATIENCE).await;
    assert!(text.ends_with("ok"), "{text}");
}

/// Checks that nothing arrives for a while: the server has not accepted the connection.
async fn waits(stream: &mut TcpStream) {
    let (text, ended) = read_to_end(stream, Duration::from_millis(200)).await;
    assert_eq!((text.as_str(), ended), ("", false));
}

/// CL-2: at the limit a further client waits, and is answered once a connection ends.
#[tokio::test]
async fn a_client_over_the_limit_waits_for_a_free_place() {
    let counters = Counters::default();
    let started = start_limited(&counters, None, Some(1)).await;
    let mut first = ask(started.address).await;
    answered(&mut first).await;
    let mut second = ask(started.address).await;
    waits(&mut second).await;
    assert_eq!(counters.hits.load(Ordering::SeqCst), 1);
    drop(first);
    answered(&mut second).await;
    stop_and_wait(started).await;
}

/// CL-2: up to the limit, connections are served side by side.
#[tokio::test]
async fn connections_up_to_the_limit_are_all_served() {
    let counters = Counters::default();
    let started = start_limited(&counters, None, Some(2)).await;
    let mut first = ask(started.address).await;
    answered(&mut first).await;
    let mut second = ask(started.address).await;
    answered(&mut second).await;
    send(&mut first, "/hit").await;
    answered(&mut first).await;
    stop_and_wait(started).await;
}

/// CL-3: half a request head holds its place until the header timeout ends it.
#[tokio::test]
async fn half_a_head_holds_a_place_until_the_timeout() {
    let counters = Counters::default();
    let timeout = Duration::from_millis(500);
    let started = start_limited(&counters, Some(timeout), Some(1)).await;
    let begun = Instant::now();
    let _first = half_head(started.address).await;
    let mut second = ask(started.address).await;
    answered(&mut second).await;
    assert!(begun.elapsed() >= Duration::from_millis(450));
    stop_and_wait(started).await;
}

/// CL-3: an upgraded connection no longer counts, although it stays open.
#[tokio::test]
async fn an_upgraded_connection_frees_its_place() {
    let counters = Counters::default();
    let started = start_limited(&counters, None, Some(1)).await;
    let mut first = TcpStream::connect(started.address).await.unwrap();
    let request = "GET /hold HTTP/1.1\r\nhost: x\r\nconnection: upgrade\r\nupgrade: test\r\n\r\n";
    first.write_all(request.as_bytes()).await.unwrap();
    let (text, _) = read_until(&mut first, "\r\n\r\n", PATIENCE).await;
    assert!(text.starts_with("HTTP/1.1 101"), "{text}");
    let mut second = ask(started.address).await;
    answered(&mut second).await;
    first.write_all(b"echo").await.unwrap();
    let (text, ended) = read_until(&mut first, "echo", PATIENCE).await;
    assert_eq!((text.as_str(), ended), ("echo", false));
    stop_and_wait(started).await;
}

thread_local! {
    /// How many warnings the current thread has logged since the subscriber was installed.
    static WARNINGS: Cell<usize> = const { Cell::new(0) };
}

/// Counts the warnings of each thread. It is the global subscriber, because `tracing` would otherwise keep a call
/// site disabled that another test reached first without one.
struct CountWarnings;

impl tracing::Subscriber for CountWarnings {
    /// Accepts every event.
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    /// Gives every span the same id: spans are not looked at.
    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    /// Ignores recorded values of spans.
    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    /// Ignores the relations between spans.
    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    /// Counts the warnings.
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            WARNINGS.set(WARNINGS.get() + 1);
        }
    }

    /// Ignores entering a span.
    fn enter(&self, _span: &tracing::span::Id) {}

    /// Ignores leaving a span.
    fn exit(&self, _span: &tracing::span::Id) {}
}

/// CL-5: reaching the limit a second time logs nothing more.
#[tokio::test]
async fn the_limit_is_logged_once() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        tracing::subscriber::set_global_default(CountWarnings).unwrap();
    });
    WARNINGS.set(0);
    let counters = Counters::default();
    let started = start_limited(&counters, None, Some(1)).await;
    let mut first = ask(started.address).await;
    answered(&mut first).await;
    let mut second = ask(started.address).await;
    drop(first);
    answered(&mut second).await;
    let mut third = ask(started.address).await;
    waits(&mut third).await;
    assert_eq!(WARNINGS.get(), 1);
    stop_and_wait(started).await;
}

/// CL-6: a stop request is obeyed at once at the limit, and the waiting client sees its connection end.
#[tokio::test]
async fn shutdown_at_the_limit_does_not_wait() {
    let counters = Counters::default();
    let started = start_limited(&counters, None, Some(1)).await;
    let mut first = ask(started.address).await;
    answered(&mut first).await;
    let mut second = ask(started.address).await;
    waits(&mut second).await;
    stop_and_wait(started).await;
    let (_, ended) = read_to_end(&mut second, PATIENCE).await;
    assert!(ended);
    assert_eq!(counters.hits.load(Ordering::SeqCst), 1);
}

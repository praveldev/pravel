//! Tests of HTTPS over real TCP (SM4 of the design notes), with the certificate of `tests/fixtures`.
//!
//! The certificate is for test use only. Every test binds port 0 and has its own counters.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::routing::get;
use pravel_core::HttpsOptions;
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, timeout},
};
use tokio_rustls::TlsConnector;

use super::*;

/// Certificate chain of the fixture.
const CERT: &[u8] = include_bytes!("../../tests/fixtures/localhost-cert.pem");

/// Private key of the fixture.
const KEY: &[u8] = include_bytes!("../../tests/fixtures/localhost-key.pem");

/// A server under test, and how many requests reached its handler.
struct Started {
    /// Where it listens.
    address: SocketAddr,
    /// Requests that reached the handler.
    hits: Arc<AtomicUsize>,
    /// Asks the server to stop.
    stop: oneshot::Sender<()>,
    /// The serving task.
    task: JoinHandle<io::Result<()>>,
}

/// Starts an HTTPS server with the fixture certificate and the given header timeout, serving `/hit`.
async fn start(header_read_timeout: Option<Duration>) -> Started {
    start_limited(header_read_timeout, None).await
}

/// Starts the server like `start`, with a limit on connections.
async fn start_limited(
    header_read_timeout: Option<Duration>,
    max_connections: Option<usize>,
) -> Started {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let service = Router::new().route(
        "/hit",
        get(move || {
            let counted = counted.clone();
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
                "secure"
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let mut options = ServeOptions::default();
    options.header_read_timeout = header_read_timeout;
    options.max_connections = max_connections;
    options.https = Some(HttpsOptions::from_pem(CERT, KEY));
    let shutdown: BoxFuture<'static, ()> = Box::pin(async move {
        let _ = stopped.await;
    });
    let task = tokio::spawn(serve(service, listener, options, shutdown));
    Started {
        address,
        hits,
        stop,
        task,
    }
}

/// Builds a client that trusts the fixture certificate and offers only `http/1.1`.
fn connector() -> TlsConnector {
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(CERT) {
        roots.add(certificate.unwrap()).unwrap();
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    TlsConnector::from(Arc::new(config))
}

/// Sends `GET /hit` over a new HTTPS connection. Returns the answer and the protocol the handshake chose.
async fn get_hit(address: SocketAddr) -> (String, Option<Vec<u8>>) {
    let stream = TcpStream::connect(address).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let mut stream = connector().connect(name, stream).await.unwrap();
    let protocol = stream.get_ref().1.alpn_protocol().map(<[u8]>::to_vec);
    let request = "GET /hit HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n";
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    // The server may end the stream without a close notice; the bytes read so far are the answer.
    let _ = stream.read_to_end(&mut answer).await;
    (String::from_utf8_lossy(&answer).into_owned(), protocol)
}

/// Reads until the stream ends or `limit` has passed. Returns what was read and whether the stream ended.
async fn read_to_end(stream: &mut TcpStream, limit: Duration) -> (Vec<u8>, bool) {
    let deadline = Instant::now() + limit;
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        match tokio::time::timeout_at(deadline, stream.read(&mut chunk)).await {
            Ok(Ok(count)) if count > 0 => {
                bytes.extend_from_slice(chunk.get(..count).unwrap_or_default())
            }
            Ok(_) => return (bytes, true),
            Err(_) => return (bytes, false),
        }
    }
}

/// Asks the server to stop and waits for it, for at most half a second.
async fn stop_and_wait(started: Started) {
    let _ = started.stop.send(());
    let ended = timeout(Duration::from_millis(500), started.task).await;
    assert!(ended.unwrap().unwrap().is_ok());
}

/// SM4-a: a client that trusts the certificate gets 200 over HTTP/1.1.
#[tokio::test]
async fn sm4_a_a_trusting_client_gets_an_answer() {
    let started = start(Some(Duration::from_secs(5))).await;
    let (answer, protocol) = get_hit(started.address).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("secure"), "{answer}");
    assert_eq!(protocol.as_deref(), Some(&b"http/1.1"[..]));
    assert_eq!(started.hits.load(Ordering::SeqCst), 1);
    stop_and_wait(started).await;
}

/// SM4-b: plain HTTP on the TLS port is closed without reaching a handler, and the server keeps serving.
#[tokio::test]
async fn sm4_b_plain_http_is_closed_and_the_server_goes_on() {
    let started = start(Some(Duration::from_secs(5))).await;
    let mut stream = TcpStream::connect(started.address).await.unwrap();
    let request = "GET /hit HTTP/1.1\r\nhost: x\r\n\r\n";
    stream.write_all(request.as_bytes()).await.unwrap();
    let (bytes, ended) = read_to_end(&mut stream, Duration::from_secs(2)).await;
    assert!(ended);
    assert!(!String::from_utf8_lossy(&bytes).contains("200"));
    assert_eq!(started.hits.load(Ordering::SeqCst), 0);
    let (answer, _) = get_hit(started.address).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    stop_and_wait(started).await;
}

/// SM4-c: a client that never starts the handshake is closed at the header timeout, and meanwhile the server
/// serves others. The test uses a short real timeout, like the other tests of the accept loop.
#[tokio::test]
async fn sm4_c_a_silent_client_is_closed_at_the_timeout() {
    let started = start(Some(Duration::from_millis(300))).await;
    let mut silent = TcpStream::connect(started.address).await.unwrap();
    let begun = Instant::now();
    let (answer, _) = get_hit(started.address).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let (_, ended) = read_to_end(&mut silent, Duration::from_secs(2)).await;
    assert!(ended);
    assert!(begun.elapsed() >= Duration::from_millis(250));
    assert_eq!(started.hits.load(Ordering::SeqCst), 1);
    stop_and_wait(started).await;
}

/// CL-3: a silent handshake holds its place until the header timeout ends it.
#[tokio::test]
async fn a_silent_handshake_holds_a_place_until_the_timeout() {
    let started = start_limited(Some(Duration::from_secs(1)), Some(1)).await;
    let begun = Instant::now();
    let _silent = TcpStream::connect(started.address).await.unwrap();
    let answer = timeout(Duration::from_secs(10), get_hit(started.address)).await;
    let (answer, _) = answer.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(begun.elapsed() >= Duration::from_millis(950));
    stop_and_wait(started).await;
}

/// A stop request ends a connection that is still in its handshake, so shutdown does not wait for it.
#[tokio::test]
async fn a_stop_request_ends_a_pending_handshake() {
    let started = start(None).await;
    let mut silent = TcpStream::connect(started.address).await.unwrap();
    // One round trip through the server makes sure it has accepted the silent connection.
    let (answer, _) = get_hit(started.address).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let waiting = started.stop.send(());
    assert!(waiting.is_ok());
    let ended = timeout(Duration::from_millis(500), started.task).await;
    assert!(ended.unwrap().unwrap().is_ok());
    let (_, closed) = read_to_end(&mut silent, Duration::from_secs(1)).await;
    assert!(closed);
}

/// SM4-d (adapter part): unusable PEM is refused by `check_options`, with an error that names HTTPS.
#[test]
fn sm4_d_invalid_pem_is_refused() {
    let mut options = ServeOptions::default();
    options.https = Some(HttpsOptions::from_pem("not pem", KEY));
    let error = check_options(&options).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("HTTPS certificate"), "{error}");
    options.https = Some(HttpsOptions::from_pem(CERT, "not pem"));
    let error = check_options(&options).unwrap_err();
    assert!(error.to_string().contains("HTTPS private key"), "{error}");
    options.https = Some(HttpsOptions::from_pem(CERT, KEY));
    assert!(check_options(&options).is_ok());
}

//! Requests sent to an application, in process or over TCP.

use std::{
    future::{Future, poll_fn},
    net::SocketAddr,
    pin::Pin,
    task::Poll,
    time::Duration,
};

use axum::{Router, body::Body, extract::Request};
use http_body_util::{
    BodyExt,
    channel::{Channel, Sender},
};
use pravel::{Bytes, HeaderMap, StatusCode, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tower::ServiceExt;

/// Request being described. Created by [`call()`].
pub struct Call {
    method: &'static str,
    uri: String,
    headers: Vec<(&'static str, String)>,
    body: String,
}

/// Describes a request without headers or body.
pub fn call(method: &'static str, uri: impl Into<String>) -> Call {
    Call {
        method,
        uri: uri.into(),
        headers: Vec::new(),
        body: String::new(),
    }
}

impl Call {
    /// Adds a header.
    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// Sets the body and its content type.
    pub fn body(self, content_type: &'static str, body: impl Into<String>) -> Self {
        let body = body.into();
        Self { body, ..self }.header("content-type", content_type)
    }

    /// Sets a body sent as `application/json`. The text may be malformed.
    pub fn json(self, body: impl Into<String>) -> Self {
        self.body("application/json", body)
    }

    /// Builds the request.
    pub fn build(self) -> Request {
        let request = Request::builder().method(self.method).uri(self.uri);
        self.headers
            .into_iter()
            .fold(request, |request, (name, value)| {
                request.header(name, value)
            })
            .body(Body::from(self.body))
            .unwrap()
    }

    /// Sends the request in process and reads the whole answer.
    pub async fn send(self, router: &Router) -> Answer {
        send(router, self.build()).await
    }

    /// Builds the request with a body that arrives in parts. The first part is already there; the test sends
    /// the rest through the returned sender, and ends the body by dropping it.
    ///
    /// Only for tests on a current-thread runtime. `Channel` of `http-body-util` 0.1 can lose the last part when
    /// the sender sends it and is dropped on another thread while the body is being polled.
    pub async fn build_streamed(self, first: &'static str) -> (Request, Sender<Bytes>) {
        let (mut sender, body) = Channel::new(8);
        sender.send_data(first.into()).await.unwrap();
        let (parts, _) = self
            .header("content-type", "application/json")
            .build()
            .into_parts();
        (Request::from_parts(parts, Body::new(body)), sender)
    }
}

/// Sends a request in process and reads the whole answer.
pub async fn send(router: &Router, request: Request) -> Answer {
    let response = router.clone().oneshot(request).await.unwrap();
    read(response).await
}

/// Runs `host` through a compiled route (`CompiledRoute::dispatch_http`) and reads the whole answer. It takes any
/// host, so a message host goes through the same chain of an HTTP route as a request does.
pub async fn dispatch(route: &pravel::CompiledRoute, host: pravel::ArgumentsHost) -> Answer {
    read(route.dispatch_http(host).await).await
}

/// Reads a whole response, from Axum or from the pipeline.
pub async fn read<B>(response: axum::http::Response<B>) -> Answer
where
    B: axum::body::HttpBody<Data = Bytes>,
    B::Error: std::fmt::Debug,
{
    let (parts, body) = response.into_parts();
    let content_type = parts.headers.get("content-type");
    Answer {
        status: parts.status,
        content_type: content_type.map(|value| value.to_str().unwrap().to_owned()),
        headers: parts.headers.clone(),
        body: body.collect().await.unwrap().to_bytes(),
    }
}

/// Response read completely.
#[derive(Debug)]
pub struct Answer {
    /// Status code.
    pub status: StatusCode,
    /// Content type, when there is one.
    pub content_type: Option<String>,
    /// All response headers.
    pub headers: HeaderMap,
    /// Body bytes.
    pub body: Bytes,
}

impl Answer {
    /// Returns the value of a response header, when it is there and is text.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    /// Returns the body as text.
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }

    /// Returns the status and the body parsed as JSON. Key order does not matter in comparisons.
    pub fn json(&self) -> (u16, Value) {
        let body = serde_json::from_slice(&self.body);
        let body = body.unwrap_or_else(|error| panic!("{error}: {:?}", self.text()));
        (self.status.as_u16(), body)
    }

    /// Returns the status and the body as text.
    pub fn plain(&self) -> (u16, &str) {
        (self.status.as_u16(), self.text())
    }
}

/// Opens a connection and sends a GET request on it, without reading the answer.
pub async fn connect(address: SocketAddr, path: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: test\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

/// Sends a GET request on a new connection. Returns the status line and everything after it.
/// Both are empty when the server closed the connection without an answer.
pub async fn get_over_tcp(address: SocketAddr, path: &str) -> (String, String) {
    let mut answer = String::new();
    let mut stream = connect(address, path).await;
    stream.read_to_string(&mut answer).await.unwrap();
    let (status, rest) = answer.split_once("\r\n").unwrap_or_default();
    (status.to_owned(), rest.to_owned())
}

/// Polls `future` exactly once. Returns its output when it was ready.
/// Stands for a timeout that expires as soon as the future has to wait, without depending on time.
pub async fn poll_once<F: Future + ?Sized>(mut future: Pin<&mut F>) -> Option<F::Output> {
    poll_fn(|cx| {
        Poll::Ready(match future.as_mut().poll(cx) {
            Poll::Ready(output) => Some(output),
            Poll::Pending => None,
        })
    })
    .await
}

/// Waits for `future`, and fails the test instead of hanging when it takes more than 10 seconds.
pub async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    let result = tokio::time::timeout(Duration::from_secs(10), future).await;
    result.unwrap_or_else(|_| panic!("timed out: {what}"))
}

/// An answer read from a socket: the status, the headers in the order they came, and the body with any chunked
/// encoding removed.
#[derive(Debug)]
pub struct Wire {
    /// Status code.
    pub status: u16,
    /// Header names in lower case, with their values.
    pub headers: Vec<(String, String)>,
    /// Body bytes, joined when the server sent them in chunks.
    pub body: Vec<u8>,
}

impl Wire {
    /// Returns the first header of that name, which must be in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(header, _)| header == name);
        found.map(|(_, value)| value.as_str())
    }

    /// Returns the body as text.
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }
}

/// The status, the headers and the offset of the body of an answer that was read from a socket.
type Head = (u16, Vec<(String, String)>, usize);

/// Splits the head of an answer read from a socket into the status and the headers.
/// Returns them with the position where the body starts.
fn parse_head(bytes: &[u8]) -> Option<Head> {
    let end = bytes.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&bytes[..end]).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Some((status, headers, end + 4))
}

/// Joins the chunks of a chunked body, up to the last chunk or the end of the bytes.
fn dechunk(mut rest: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    while let Some(line_end) = rest.windows(2).position(|window| window == b"\r\n") {
        let size = std::str::from_utf8(&rest[..line_end]).unwrap();
        let size = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if size == 0 || rest.len() < line_end + 2 + size {
            break;
        }
        body.extend_from_slice(&rest[line_end + 2..line_end + 2 + size]);
        rest = rest.get(line_end + 2 + size + 2..).unwrap_or_default();
    }
    body
}

/// Sends a request on a new connection, with `connection: close`, and reads the answer until the server closes it.
/// A request line that no server answers (a refused connection) gives status 0.
pub async fn exchange(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> Wire {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\nhost: test\r\nconnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    // A reset after the answer is the same end of the answer as a close.
    let _ = stream.read_to_end(&mut bytes).await;
    let Some((status, headers, start)) = parse_head(&bytes) else {
        return Wire {
            status: 0,
            headers: Vec::new(),
            body: bytes,
        };
    };
    let rest = &bytes[start..];
    let chunked = headers
        .iter()
        .any(|(name, value)| name == "transfer-encoding" && value.contains("chunked"));
    Wire {
        status,
        headers,
        body: if chunked {
            dechunk(rest)
        } else {
            rest.to_vec()
        },
    }
}

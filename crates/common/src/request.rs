//! The HTTP request as seen by handlers and enhancers.

use std::{
    error::Error,
    fmt,
    future::{Future, poll_fn},
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker, ready},
};

use bytes::{Bytes, BytesMut};
use http::{Extensions, HeaderMap, Method, Uri, header::CONTENT_TYPE};
use http_body_util::BodyExt;
use serde_json::Value;

use crate::{
    BadRequestException, Body, Exception, MetadataKey, PayloadTooLargeException, Result,
    UnsupportedMediaTypeException, urlencoded::urlencoded_pairs, urlencoded_to_value,
};

/// The maximum body size in bytes of one route or of every route of a controller, for `set_metadata`. The route
/// wins over its controller, and both win over `App::set_body_limit`, whether they raise or lower it. NestJS has no
/// such key: there the Express body parser is configured for the paths of the route.
pub static BODY_LIMIT: MetadataKey<usize> = MetadataKey::new("pravel:body-limit");

/// An HTTP request, independent of the server library (`Request` in NestJS).
pub struct HttpRequest {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    params: Vec<(Arc<str>, String)>,
    body: Mutex<BodyState>,
    /// Made by the first reader of the body.
    waiters: OnceLock<Arc<BodyWaiters>>,
    body_limit: AtomicUsize,
    /// The pairs of the query, filled by the first `query_field`.
    query: OnceLock<Vec<(String, String)>>,
    pub(crate) extensions: Extensions,
}

/// What happened to the body so far. Readers share it, so none of them owns the progress made.
enum BodyState {
    /// Not read completely yet. The buffer is empty until the first data frame.
    Reading {
        /// Rest of the body.
        stream: Body,
        /// Data received so far.
        buffer: BytesMut,
    },
    /// Read completely.
    Read {
        /// The whole body.
        bytes: Bytes,
        /// Filled by the first `body_field`.
        parsed: Option<Arc<Value>>,
    },
    /// Reading failed; repeated reads fail the same way.
    Failed(BodyError),
    /// Handed out as a stream.
    Taken,
}

/// Why reading the body failed.
#[derive(Clone, Copy)]
enum BodyError {
    /// It is larger than the limit.
    TooLarge,
    /// The client stream broke.
    Broken,
}

impl BodyError {
    /// Creates the exception reported for this failure.
    fn exception(self) -> Exception {
        match self {
            Self::TooLarge => PayloadTooLargeException::new("request entity too large").into(),
            Self::Broken => BadRequestException::new("request aborted").into(),
        }
    }
}

/// The body was read after `take_body`. A mistake of the application, so it is not an HTTP exception.
#[derive(Debug)]
struct BodyTaken;

impl fmt::Display for BodyTaken {
    /// Describes the mistake.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the request body cannot be read, because `take_body` handed it out")
    }
}

impl Error for BodyTaken {}

/// Wakes every task waiting for the body. It is the waker given to the stream, which remembers only one:
/// with a reader's own waker, the others would wait forever once that reader is dropped or paused.
#[derive(Default)]
struct BodyWaiters {
    wakers: Mutex<Vec<Waker>>,
}

impl BodyWaiters {
    /// Adds a waker unless an equivalent one is waiting already.
    fn register(&self, waker: &Waker) {
        let mut wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
        if !wakers.iter().any(|known| known.will_wake(waker)) {
            wakers.push(waker.clone());
        }
    }

    /// Removes and wakes all waiting tasks. Releases the lock before waking.
    fn wake_all(&self) {
        let wakers = {
            let mut wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *wakers)
        };
        wakers.into_iter().for_each(Waker::wake);
    }
}

impl Wake for BodyWaiters {
    /// Wakes all waiting tasks.
    fn wake(self: Arc<Self>) {
        self.wake_all();
    }

    /// Wakes all waiting tasks.
    fn wake_by_ref(self: &Arc<Self>) {
        self.wake_all();
    }
}

impl HttpRequest {
    /// Builds a request from its head, the matched path parameters, the body and the maximum body size in bytes.
    pub fn new(
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        params: Vec<(Arc<str>, String)>,
        body: Body,
        body_limit: usize,
    ) -> Self {
        Self {
            method,
            uri,
            headers,
            params,
            body: Mutex::new(BodyState::Reading {
                stream: body,
                buffer: BytesMut::new(),
            }),
            waiters: OnceLock::new(),
            body_limit: AtomicUsize::new(body_limit),
            query: OnceLock::new(),
            extensions: Extensions::new(),
        }
    }

    /// Attaches values set before the pipeline, such as those of Tower layers.
    /// `ArgumentsHost::http` makes them available through `extension`. Meant for adapters.
    pub fn with_extensions(self, extensions: Extensions) -> Self {
        Self { extensions, ..self }
    }

    /// Changes the maximum body size in bytes for what is read from now on. A body that was read, or that failed,
    /// stays as it is. The pipeline calls it for a route with [`BODY_LIMIT`]; middleware and guards may call it too.
    /// It corresponds to the `limit` of the Express body parser, set for one request.
    pub fn set_body_limit(&self, bytes: usize) {
        self.body_limit.store(bytes, Ordering::Relaxed);
    }

    /// Returns the HTTP method.
    pub fn method(&self) -> &Method {
        &self.method
    }

    /// Returns the request URI, including the query.
    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    /// Returns the request headers.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// Returns one decoded path parameter, or `None` when the route does not define it.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| &**key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Reads one query key (`req.query[name]`); `Null` when it is missing, an array when it is repeated. The query
    /// is parsed once for all calls. Fails with `BadRequestException` when it cannot be decoded.
    #[doc(hidden)]
    pub fn query_field(&self, name: &str) -> Result<Value> {
        let pairs = match self.query.get() {
            Some(pairs) => pairs,
            None => {
                let pairs = urlencoded_pairs(self.uri.query().unwrap_or_default().as_bytes())?;
                self.query.get_or_init(|| pairs)
            }
        };
        let found = pairs.iter().filter(|(key, _)| key == name);
        let mut values = found.map(|(_, value)| Value::String(value.clone()));
        Ok(match (values.next(), values.next()) {
            (None, _) => Value::Null,
            (Some(value), None) => value,
            (Some(a), Some(b)) => Value::Array([a, b].into_iter().chain(values).collect()),
        })
    }

    /// Reads the whole body once and caches it. Fails with `PayloadTooLargeException` over the limit,
    /// `BadRequestException` when the client stream breaks, and a non-HTTP error (a 500) when the stream was taken.
    /// Safe to cancel, repeat and call concurrently.
    pub async fn bytes(&self) -> Result<Bytes> {
        poll_fn(|cx| self.poll_bytes(cx)).await
    }

    /// Advances reading as far as the data received allows. Fails like [`HttpRequest::bytes`].
    fn poll_bytes(&self, cx: &mut Context<'_>) -> Poll<Result<Bytes>> {
        let mut state = self.lock_body();
        let result = match &mut *state {
            BodyState::Read { bytes, .. } => return Poll::Ready(Ok(bytes.clone())),
            BodyState::Failed(error) => return Poll::Ready(Err(error.exception())),
            BodyState::Taken => return Poll::Ready(Err(BodyTaken.into())),
            BodyState::Reading { stream, buffer } => {
                // Before polling the stream, which may wake at once.
                let waiters = self.waiters.get_or_init(Arc::default);
                waiters.register(cx.waker());
                let waker = Waker::from(waiters.clone());
                let mut cx = Context::from_waker(&waker);
                let limit = self.body_limit.load(Ordering::Relaxed);
                ready!(poll_body(stream, buffer, limit, &mut cx))
            }
        };
        let finished = match &result {
            Ok(bytes) => BodyState::Read {
                bytes: bytes.clone(),
                parsed: None,
            },
            Err(error) => BodyState::Failed(*error),
        };
        self.replace_body(state, finished);
        Poll::Ready(result.map_err(BodyError::exception))
    }

    /// Reads the body as JSON or urlencoded data, by content type (`req.body`). An empty body is `{}` for a JSON or urlencoded content type, else `Value::Null`.
    /// Fails with `BadRequestException` on bad syntax and `UnsupportedMediaTypeException` on other content types.
    ///
    /// As in NestJS, a JSON body must be an object or an array. To accept another value, parse
    /// [`HttpRequest::bytes`].
    pub async fn body_value(&self) -> Result<Value> {
        let bytes = self.bytes().await?;
        match self.parsed() {
            Some(parsed) => Ok(Value::clone(&parsed)),
            None => self.parse(&bytes),
        }
    }

    /// Reads the body and returns it when it is JSON by its content type and no tree of it is cached, so that
    /// `PipeTransform::decode_body` may read it. Fails like [`HttpRequest::bytes`].
    #[doc(hidden)]
    pub async fn unparsed_json(&self) -> Result<Option<Bytes>> {
        let bytes = self.bytes().await?;
        let json = self.is_media_type("application/json");
        Ok((json && self.parsed().is_none()).then_some(bytes))
    }

    /// Reads one top-level field of the body (`req.body[name]`); `Null` when it is missing or the body is not
    /// an object. Parses the body once for all calls. Fails like [`HttpRequest::body_value`].
    pub async fn body_field(&self, name: &str) -> Result<Value> {
        let bytes = self.bytes().await?;
        let parsed = match self.parsed() {
            Some(parsed) => parsed,
            None => {
                let value = Arc::new(self.parse(&bytes)?);
                if let BodyState::Read { parsed, .. } = &mut *self.lock_body() {
                    *parsed = Some(value.clone());
                }
                value
            }
        };
        Ok(parsed.get(name).cloned().unwrap_or(Value::Null))
    }

    /// Takes the raw body stream. Returns `None` once any of the body was read or the stream was taken.
    /// The body limit does not apply to the stream: the caller must limit it.
    pub fn take_body(&self) -> Option<Body> {
        let state = self.lock_body();
        match &*state {
            BodyState::Reading { buffer, .. } if buffer.is_empty() => {}
            _ => return None,
        }
        match self.replace_body(state, BodyState::Taken) {
            BodyState::Reading { stream, .. } => Some(stream),
            _ => None,
        }
    }

    /// Returns the cached JSON tree, if a field was read before.
    fn parsed(&self) -> Option<Arc<Value>> {
        match &*self.lock_body() {
            BodyState::Read { parsed, .. } => parsed.clone(),
            _ => None,
        }
    }

    /// Parses a complete body by content type. Fails like [`HttpRequest::body_value`].
    fn parse(&self, bytes: &[u8]) -> Result<Value> {
        let json = self.is_media_type("application/json");
        let form = self.is_media_type("application/x-www-form-urlencoded");
        match (json, form) {
            // body-parser leaves `{}` for an empty JSON or urlencoded body.
            (true, _) | (_, true) if bytes.is_empty() => Ok(Value::Object(Default::default())),
            (true, _) => parse_json(bytes),
            (_, true) => urlencoded_to_value(bytes),
            _ if bytes.is_empty() => Ok(Value::Null),
            _ => Err(UnsupportedMediaTypeException::new(
                "expected application/json or application/x-www-form-urlencoded",
            )
            .into()),
        }
    }

    /// Tells whether the content type, without its parameters and in any case, is `expected`.
    fn is_media_type(&self, expected: &str) -> bool {
        let value = self.headers.get(CONTENT_TYPE);
        let essence = value.and_then(|value| value.to_str().ok()?.split(';').next());
        essence.is_some_and(|essence| essence.trim().eq_ignore_ascii_case(expected))
    }

    /// Locks the body state, recovering from a poisoned lock.
    fn lock_body(&self) -> MutexGuard<'_, BodyState> {
        self.body.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores a final state, releases the lock, then wakes all readers. Returns the previous state.
    fn replace_body(&self, mut state: MutexGuard<'_, BodyState>, new: BodyState) -> BodyState {
        let old = std::mem::replace(&mut *state, new);
        drop(state);
        // A reader registers under the lock of the state, so this sees every one that has to be woken.
        if let Some(waiters) = self.waiters.get() {
            waiters.wake_all();
        }
        old
    }
}

/// Moves frames into `buffer` until the stream is pending or ends. Returns the whole body at the end.
/// Fails when the stream breaks or the body exceeds `limit` bytes.
fn poll_body(
    stream: &mut Body,
    buffer: &mut BytesMut,
    limit: usize,
    cx: &mut Context<'_>,
) -> Poll<Result<Bytes, BodyError>> {
    loop {
        let mut frame = stream.frame();
        let Some(frame) = ready!(Pin::new(&mut frame).poll(cx)) else {
            return Poll::Ready(Ok(buffer.split().freeze()));
        };
        // Trailers are ignored.
        if let Ok(data) = frame.map_err(|_| BodyError::Broken)?.into_data() {
            // The limit may have been lowered below what is buffered already.
            if data.len() > limit.saturating_sub(buffer.len()) {
                return Poll::Ready(Err(BodyError::TooLarge));
            }
            buffer.extend_from_slice(&data);
        }
    }
}

/// Tells whether the first byte that is not blank starts a JSON object or array.
pub(crate) fn holds_a_container(bytes: &[u8]) -> bool {
    let first = bytes
        .iter()
        .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'));
    matches!(first, Some(b'{' | b'['))
}

/// Parses a JSON object or array, like body-parser with `strict: true`. Fails with `BadRequestException` otherwise.
fn parse_json(bytes: &[u8]) -> Result<Value> {
    if !holds_a_container(bytes) {
        let message = "the JSON body must be an object or an array";
        return Err(BadRequestException::new(message).into());
    }
    serde_json::from_slice(bytes)
        .map_err(|error| BadRequestException::new(error.to_string()).into())
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use http::HeaderValue;
    use http_body_util::channel::{Channel, Sender};
    use serde_json::json;

    use super::*;
    use crate::test_util::{body, run};

    /// Builds a POST request with a body limit of 16 bytes.
    fn request(content_type: &'static str, content: Body) -> HttpRequest {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
        HttpRequest::new(
            Method::POST,
            Uri::from_static("/"),
            headers,
            Vec::new(),
            content,
            16,
        )
    }

    /// Returns the status of a failed read.
    fn status<T: std::fmt::Debug>(result: Result<T>) -> u16 {
        let error = result.unwrap_err();
        error.as_http().unwrap().get_status().as_u16()
    }

    /// The body is cached after the first read and cannot be taken afterwards.
    #[test]
    fn read_is_cached() {
        let request = request("application/json", body("[1]"));
        assert_eq!(run(request.bytes()).unwrap(), "[1]");
        assert_eq!(run(request.body_value()).unwrap(), json!([1]));
        assert!(request.take_body().is_none());
        assert_eq!(run(request.bytes()).unwrap(), "[1]");
    }

    /// A taken stream cannot be read or taken again.
    #[test]
    fn taken_body() {
        let request = request("application/json", body("[1]"));
        assert!(request.take_body().is_some());
        assert!(request.take_body().is_none());
        assert!(request.waiters.get().is_none());
        let error = run(request.bytes()).unwrap_err();
        assert!(error.as_http().is_none(), "{error}");
    }

    /// The limit is inclusive, and exceeding it fails the same way on every read.
    #[test]
    fn body_limit() {
        let exact = request("application/json", body(&"1".repeat(16)));
        assert_eq!(run(exact.bytes()).unwrap().len(), 16);
        let over = request("application/json", body(&"1".repeat(17)));
        assert_eq!(status(run(over.bytes())), 413);
        assert_eq!(status(run(over.bytes())), 413);
    }

    /// BL-5: a limit changed before the first read applies, whether it is higher or lower.
    #[test]
    fn a_changed_limit_applies_to_the_first_read() {
        let raised = request("application/json", body(&"1".repeat(32)));
        raised.set_body_limit(32);
        assert_eq!(run(raised.bytes()).unwrap().len(), 32);
        let lowered = request("application/json", body("12345"));
        lowered.set_body_limit(4);
        assert_eq!(status(run(lowered.bytes())), 413);
    }

    /// BL-5: a limit lowered below what is buffered fails the next data, without an underflow.
    #[test]
    fn a_limit_below_the_buffered_data_fails_the_next_data() {
        let (request, mut sender) = streamed();
        send(&mut sender, "[1,2,3,");
        assert!(poll(pin!(request.bytes())).0.is_pending());
        request.set_body_limit(2);
        send(&mut sender, "4]");
        drop(sender);
        assert_eq!(status(run(request.bytes())), 413);
    }

    /// BL-5: a change of the limit leaves a body that was read, or that failed, as it is.
    #[test]
    fn a_finished_body_ignores_a_changed_limit() {
        let failed = request("application/json", body(&"1".repeat(17)));
        assert_eq!(status(run(failed.bytes())), 413);
        failed.set_body_limit(32);
        assert_eq!(status(run(failed.bytes())), 413);
        let read = request("application/json", body("[1]"));
        assert_eq!(run(read.bytes()).unwrap(), "[1]");
        read.set_body_limit(0);
        assert_eq!(run(read.bytes()).unwrap(), "[1]");
    }

    /// A broken client stream is a bad request.
    #[test]
    fn broken_stream() {
        // Going over the limit is the easiest way to make a stream fail.
        let limited = http_body_util::Limited::new(body("ab"), 1);
        let broken = limited.map_err(|_| std::io::Error::other("reset"));
        let request = request("application/json", Body::new(broken));
        assert_eq!(status(run(request.bytes())), 400);
    }

    /// The content type selects the parser; an empty body is `{}` for the two known types, else null.
    #[test]
    fn body_by_content_type() {
        let form = request("application/x-www-form-urlencoded", body("a=1&a=2"));
        assert_eq!(run(form.body_value()).unwrap(), json!({ "a": ["1", "2"] }));
        let json = request("Application/JSON; charset=utf-8", body("{}"));
        assert_eq!(run(json.body_value()).unwrap(), json!({}));
        assert_eq!(
            status(run(request("application/json", body("{")).body_value())),
            400
        );
        assert_eq!(
            status(run(request("text/plain", body("x")).body_value())),
            415
        );
        assert_eq!(
            run(request("text/plain", body("")).body_value()).unwrap(),
            Value::Null
        );
        assert_eq!(
            run(request("application/json; charset=utf-8", body("")).body_value()).unwrap(),
            json!({})
        );
        assert_eq!(
            run(request("application/x-www-form-urlencoded", body("")).body_value()).unwrap(),
            json!({})
        );
    }

    /// Upper case and parameters do not change which parser reads a body, also an empty one.
    #[test]
    fn content_types_ignore_case_and_parameters() {
        let form = "APPLICATION/X-WWW-FORM-URLENCODED ; charset=UTF-8";
        for (content_type, text, expected) in [
            (form, "a=1", json!({ "a": "1" })),
            (form, "", json!({})),
            ("APPLICATION/JSON ; charset=UTF-8", "[1]", json!([1])),
            ("APPLICATION/JSON ; charset=UTF-8", "", json!({})),
            ("application/jsonx", "", Value::Null),
        ] {
            let value = run(request(content_type, body(text)).body_value());
            assert_eq!(value.unwrap(), expected, "{content_type} {text}");
        }
    }

    /// Waker that counts its calls.
    #[derive(Default)]
    struct Counter(AtomicUsize);

    impl Wake for Counter {
        /// Counts the call.
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Polls a future once. Returns whether it was ready, and the counter of its waker.
    fn poll<F: Future>(future: Pin<&mut F>) -> (Poll<F::Output>, Arc<Counter>) {
        let counter = Arc::new(Counter::default());
        let waker = Waker::from(counter.clone());
        (future.poll(&mut Context::from_waker(&waker)), counter)
    }

    /// Builds a JSON request whose body is sent through the returned sender.
    fn streamed() -> (HttpRequest, Sender<Bytes>) {
        let (sender, channel) = Channel::new(4);
        let content = Body::new(channel);
        (request("application/json", content), sender)
    }

    /// Sends one part of the body.
    fn send(sender: &mut Sender<Bytes>, part: &'static str) {
        run(sender.send_data(part.into())).unwrap();
    }

    /// A dropped read keeps its progress, and prevents taking the stream.
    #[test]
    fn dropped_reader() {
        let (request, mut sender) = streamed();
        send(&mut sender, "[1,");
        assert!(poll(pin!(request.bytes())).0.is_pending());
        assert!(request.take_body().is_none());
        send(&mut sender, "2]");
        drop(sender);
        assert_eq!(run(request.bytes()).unwrap(), "[1,2]");
    }

    /// New data wakes every reader, and any of them can finish while the others are paused or gone.
    #[test]
    fn simultaneous_readers() {
        let (request, mut sender) = streamed();
        let (mut first, mut paused) = (pin!(request.bytes()), pin!(request.bytes()));
        let (_, woken) = poll(first.as_mut());
        let (_, paused_woken) = poll(paused.as_mut());
        {
            let mut last = pin!(request.bytes());
            assert!(poll(last.as_mut()).0.is_pending());
        }
        send(&mut sender, "[1,2]");
        drop(sender);
        assert!(woken.0.load(Ordering::Relaxed) > 0);
        assert!(paused_woken.0.load(Ordering::Relaxed) > 0);
        let Poll::Ready(result) = poll(first).0 else {
            panic!("the first reader did not finish");
        };
        assert_eq!(result.unwrap(), "[1,2]");
        assert_eq!(run(paused).unwrap(), "[1,2]");
    }

    /// Taking the stream wakes waiting readers, which then fail.
    #[test]
    fn taking_wakes_readers() {
        let (request, sender) = streamed();
        let mut waiting = pin!(request.bytes());
        let (_, first) = poll(waiting.as_mut());
        assert!(request.take_body().is_some());
        assert_eq!(first.0.load(Ordering::Relaxed), 1);
        let Poll::Ready(result) = poll(waiting).0 else {
            panic!("the reader did not notice that the body was taken");
        };
        assert!(result.is_err());
        drop(sender);
    }

    /// Polling one read many times with one waker registers it once.
    #[test]
    fn wakers_are_not_repeated() {
        let (request, _sender) = streamed();
        let mut read = pin!(request.bytes());
        let waker = Waker::from(Arc::new(Counter::default()));
        let mut cx = Context::from_waker(&waker);
        for _ in 0..3 {
            assert!(read.as_mut().poll(&mut cx).is_pending());
        }
        let waiters = request.waiters.get().unwrap();
        assert_eq!(waiters.wakers.lock().unwrap().len(), 1);
    }

    /// Fields are copies of one cached tree; `body_value` alone does not cache.
    #[test]
    fn body_fields() {
        let object = request("application/json", body(r#"{"a":[1],"b":2}"#));
        assert_eq!(run(object.body_value()).unwrap()["b"], 2);
        assert!(object.parsed().is_none());
        assert_eq!(run(object.body_field("a")).unwrap(), json!([1]));
        assert!(object.parsed().is_some());
        assert_eq!(run(object.body_field("c")).unwrap(), Value::Null);
        assert_eq!(run(object.body_value()).unwrap()["b"], 2);
        let array = request("application/json", body("[1]"));
        assert_eq!(run(array.body_field("a")).unwrap(), Value::Null);
    }

    /// JSON scalars and blank bodies are rejected; whitespace before an object or array is not.
    #[test]
    fn strict_json() {
        for text in ["5", "\"x\"", "true", "null", " \n"] {
            let result = run(request("application/json", body(text)).body_value());
            let error = result.unwrap_err().to_string();
            assert_eq!(error, "the JSON body must be an object or an array");
        }
        let padded = request("application/json", body(" \t\r\n[1]"));
        assert_eq!(run(padded.body_value()).unwrap(), json!([1]));
    }
}

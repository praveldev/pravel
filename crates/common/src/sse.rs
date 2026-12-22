//! Server-sent events.

use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use bytes::Bytes;
use futures_core::Stream;
use http::{HeaderName, HeaderValue};
use http_body::Frame;
use serde::Serialize;
use serde_json::Value;

use crate::{Body, Exception, HttpResponse, Reply, Result};

/// One server-sent event (`MessageEvent`).
///
/// A line break inside the data starts a new `data:` line. Line breaks are removed from the id and the event name,
/// so a value cannot add fields to the event.
#[derive(Clone, Debug)]
pub struct MessageEvent {
    data: String,
    id: Option<String>,
    event_type: Option<String>,
    retry: Option<Duration>,
}

impl MessageEvent {
    /// Creates an event. A string is sent as it is; any other value as JSON. Fails when the value cannot be
    /// serialized.
    pub fn new<T: Serialize>(data: T) -> Result<Self> {
        let data = match serde_json::to_value(data)? {
            Value::String(text) => text,
            other => other.to_string(),
        };
        Ok(Self {
            data,
            id: None,
            event_type: None,
            retry: None,
        })
    }

    /// Sets the event id (`id`).
    pub fn id(self, id: impl Into<String>) -> Self {
        Self {
            id: Some(id.into()),
            ..self
        }
    }

    /// Sets the event name (`type`, written as `event:`). Rust reserves `type`.
    pub fn event_type(self, name: impl Into<String>) -> Self {
        Self {
            event_type: Some(name.into()),
            ..self
        }
    }

    /// Sets the reconnection delay (`retry`), in whole milliseconds.
    pub fn retry(self, delay: Duration) -> Self {
        Self {
            retry: Some(delay),
            ..self
        }
    }

    /// Writes the event as the text of the event stream, in the field order of NestJS: `event`, `id`, `retry`, then
    /// one `data` line per line of the data, then an empty line. An event without an id gets the next value of
    /// `last_id`, the counter of the stream; an explicit id does not advance it.
    fn encode(&self, last_id: &mut u64) -> Bytes {
        let mut text = String::with_capacity(self.data.len() + 16);
        let clean = |value: &str| {
            value
                .chars()
                .filter(|c| !matches!(c, '\r' | '\n'))
                .collect::<String>()
        };
        if let Some(name) = &self.event_type {
            push_field(&mut text, "event", &clean(name));
        }
        let id = self.id.as_deref().map(clean).unwrap_or_else(|| {
            *last_id += 1;
            last_id.to_string()
        });
        push_field(&mut text, "id", &id);
        if let Some(delay) = self.retry {
            let millis = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
            push_field(&mut text, "retry", &millis.to_string());
        }
        push_data(&mut text, &self.data);
        text.push('\n');
        Bytes::from(text)
    }
}

/// Appends `name: value` and a line break. The value has no line break.
fn push_field(text: &mut String, name: &str, value: &str) {
    text.push_str(name);
    text.push_str(": ");
    text.push_str(value);
    text.push('\n');
}

/// Appends one `data:` line for each line of `data`. A line ends at `\n`, `\r` or `\r\n`, so every `\r\n` makes one
/// break, and an empty string still makes one empty line.
fn push_data(text: &mut String, data: &str) {
    text.push_str("data: ");
    let mut chars = data.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                text.push_str("\ndata: ");
            }
            other => text.push(other),
        }
    }
    text.push('\n');
}

impl Reply {
    /// Streams server-sent events (`@Sse()`). Polls the stream once without waiting: an error that is ready at once
    /// is returned, so that it reaches the exception filters; otherwise the response starts with the SSE headers.
    /// A later error is logged and sent as an `error` event with a safe message, then the stream ends. The stream
    /// is dropped when the client disconnects, or when the response is dropped before it was sent.
    ///
    /// The status is the route's. Fails with the error that the stream gave at its first poll.
    pub async fn sse<S>(events: S) -> Result<Reply>
    where
        S: Stream<Item = Result<MessageEvent>> + Send + 'static,
    {
        let mut events = Box::pin(events);
        let first = std::future::poll_fn(|cx| Poll::Ready(events.as_mut().poll_next(cx))).await;
        let (pending, ended) = match first {
            Poll::Ready(Some(Err(error))) => return Err(error),
            Poll::Ready(Some(Ok(event))) => (Some(event), false),
            Poll::Ready(None) => (None, true),
            Poll::Pending => (None, false),
        };
        let body = SseBody {
            events,
            pending,
            ended,
            last_id: 0,
        };
        let mut response = HttpResponse::new(Body::new(body));
        for (name, value) in HEADERS {
            let (name, value) = (
                HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
            response.headers_mut().insert(name, value);
        }
        Ok(Reply::http_with_route_status(response))
    }
}

/// The headers of an event stream, as NestJS sends them.
const HEADERS: [(&str, &str); 6] = [
    ("content-type", "text/event-stream"),
    ("connection", "keep-alive"),
    (
        "cache-control",
        "private, no-cache, no-store, must-revalidate, max-age=0, no-transform",
    ),
    ("pragma", "no-cache"),
    ("expires", "0"),
    ("x-accel-buffering", "no"),
];

/// The body of an event stream: the encoded events, until the stream ends or fails.
struct SseBody<S> {
    events: Pin<Box<S>>,
    /// An event that was read before the response started and has not been sent.
    pending: Option<MessageEvent>,
    /// Whether the stream is over, because it ended or failed.
    ended: bool,
    /// The last id given to an event that had none.
    last_id: u64,
}

impl<S: Stream<Item = Result<MessageEvent>> + Send + 'static> http_body::Body for SseBody<S> {
    type Data = Bytes;
    type Error = Infallible;

    /// Sends the pending event, or the next one of the stream. An error ends the body after one `error` event.
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let this = self.get_mut();
        let event = match this.pending.take() {
            Some(event) => event,
            None if this.ended => return Poll::Ready(None),
            None => match this.events.as_mut().poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(event))) => event,
                Poll::Ready(Some(Err(error))) => {
                    this.ended = true;
                    error_event(&error)
                }
                Poll::Ready(None) => {
                    this.ended = true;
                    return Poll::Ready(None);
                }
            },
        };
        let chunk = event.encode(&mut this.last_id);
        Poll::Ready(Some(Ok(Frame::data(chunk))))
    }

    /// Reports the end once the stream is over and nothing is pending.
    fn is_end_stream(&self) -> bool {
        self.ended && self.pending.is_none()
    }
}

/// Logs an error of the stream and makes the event sent to the client. The client gets the message of an HTTP
/// exception and `Internal server error` for anything else.
fn error_event(error: &Exception) -> MessageEvent {
    tracing::error!(error = ?error, "server-sent events stream failed: {error}");
    let message = match error.as_http() {
        Some(http) => http.to_string(),
        None => "Internal server error".to_owned(),
    };
    MessageEvent {
        data: message,
        id: None,
        event_type: Some("error".to_owned()),
        retry: None,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    use http::StatusCode;
    use http_body_util::BodyExt;
    use serde_json::json;

    use super::*;
    use crate::{NotFoundException, test_util::run};

    /// A stream that gives its items in order, then waits forever or ends.
    struct Script {
        items: VecDeque<Result<MessageEvent>>,
        /// Whether the stream ends after the items instead of waiting.
        ends: bool,
        /// Set when the stream is dropped.
        dropped: Arc<AtomicBool>,
    }

    impl Script {
        /// Creates a stream that ends after `items`.
        fn ending(items: Vec<Result<MessageEvent>>) -> Self {
            Self {
                items: items.into(),
                ends: true,
                dropped: Arc::default(),
            }
        }
    }

    impl Stream for Script {
        type Item = Result<MessageEvent>;

        /// Gives the next item; at the end it is `None` or `Pending` as configured.
        fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            match self.items.pop_front() {
                Some(item) => Poll::Ready(Some(item)),
                None if self.ends => Poll::Ready(None),
                None => Poll::Pending,
            }
        }
    }

    impl Drop for Script {
        /// Records the drop.
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    /// Creates an event with string data.
    fn event(data: &str) -> MessageEvent {
        MessageEvent::new(data).unwrap()
    }

    /// Reads the response of a reply to its end and returns it as text with the response head.
    fn read_all(reply: Reply) -> (http::response::Parts, String) {
        let (head, body) = reply.into_http(StatusCode::OK).unwrap().into_parts();
        let bytes = run(body.collect()).unwrap().to_bytes();
        (head, String::from_utf8(bytes.to_vec()).unwrap())
    }

    /// Encodes one event as text, without the id that an event gets when it has none.
    fn encoded(event: &MessageEvent) -> String {
        let text = String::from_utf8(event.encode(&mut 0).to_vec()).unwrap();
        if event.id.is_some() {
            text
        } else {
            text.replacen("id: 1\n", "", 1)
        }
    }

    /// SS1-a: three events with every field give the exact text, and the headers are those of NestJS.
    #[test]
    fn ss1_a_events_and_headers() {
        let events = vec![
            Ok(event("one")
                .id("1")
                .event_type("tick")
                .retry(Duration::from_millis(1500))),
            Ok(event("two").id("2")),
            Ok(event("three")),
        ];
        let reply = run(Reply::sse(Script::ending(events))).unwrap();
        // The status is the route's: no explicit one was set.
        assert_eq!(reply.status(), None);
        let (head, text) = read_all(reply);
        let expected = "event: tick\nid: 1\nretry: 1500\ndata: one\n\n\
                        id: 2\ndata: two\n\n\
                        id: 1\ndata: three\n\n";
        assert_eq!(text, expected);
        assert_eq!(head.status, 200);
        let header = |name: &str| head.headers[name].to_str().unwrap().to_owned();
        assert_eq!(header("content-type"), "text/event-stream");
        assert_eq!(header("connection"), "keep-alive");
        assert_eq!(
            header("cache-control"),
            "private, no-cache, no-store, must-revalidate, max-age=0, no-transform"
        );
        assert_eq!(header("pragma"), "no-cache");
        assert_eq!(header("expires"), "0");
        assert_eq!(header("x-accel-buffering"), "no");
    }

    /// SS1-b: string data is sent as it is, other values as JSON, and every kind of line break makes a data line.
    #[test]
    fn ss1_b_data_forms() {
        assert_eq!(encoded(&event("plain")), "data: plain\n\n");
        let object = MessageEvent::new(json!({ "a": [1, "x\ny"] })).unwrap();
        assert_eq!(encoded(&object), "data: {\"a\":[1,\"x\\ny\"]}\n\n");
        assert_eq!(encoded(&MessageEvent::new(5).unwrap()), "data: 5\n\n");
        assert_eq!(encoded(&event("a\nb")), "data: a\ndata: b\n\n");
        assert_eq!(encoded(&event("a\r\nb")), "data: a\ndata: b\n\n");
        assert_eq!(encoded(&event("a\rb")), "data: a\ndata: b\n\n");
        assert_eq!(
            encoded(&event("a\n\nb\r\r")),
            "data: a\ndata: \ndata: b\ndata: \ndata: \n\n"
        );
        assert_eq!(encoded(&event("")), "data: \n\n");
        assert_eq!(encoded(&event("a\r\n")), "data: a\ndata: \n\n");
    }

    /// Line breaks in the id and the event name cannot start another field or end the event.
    #[test]
    fn breaks_cannot_inject_fields() {
        let hostile = event("x")
            .id("1\r\nevent: evil\n\ndata: forged")
            .event_type("a\nretry: 0\rid: 9");
        let text = encoded(&hostile);
        assert_eq!(
            text,
            "event: aretry: 0id: 9\nid: 1event: evildata: forged\ndata: x\n\n"
        );
        // Every line of the output starts with a known field, and there is a single event.
        assert_eq!(text.matches("\n\n").count(), 1);
        assert!(text.lines().filter(|l| !l.is_empty()).all(|l| {
            ["event: ", "id: ", "retry: ", "data: "]
                .iter()
                .any(|field| l.starts_with(field))
        }));
    }

    /// A value that cannot be serialized makes no event.
    #[test]
    fn unserializable_data_fails() {
        let keys = std::collections::HashMap::from([((1, 2), 1)]);
        assert!(MessageEvent::new(keys).is_err());
    }

    /// SS2-a: an error that is ready at the first poll is returned, so that the filters can answer.
    #[test]
    fn ss2_a_first_error_is_returned() {
        let stream = Script::ending(vec![Err(NotFoundException::new("gone").into())]);
        let error = run(Reply::sse(stream)).unwrap_err();
        assert_eq!(error.as_http().unwrap().get_status(), 404);
    }

    /// SS2-b: an error after two events gives an `error` event with its message, and then the end.
    #[test]
    fn ss2_b_later_error_becomes_an_event() {
        let items = vec![
            Ok(event("a")),
            Ok(event("b")),
            Err(NotFoundException::new("gone").into()),
            Ok(event("never")),
        ];
        let (_, text) = read_all(run(Reply::sse(Script::ending(items))).unwrap());
        assert_eq!(
            text,
            "id: 1\ndata: a\n\nid: 2\ndata: b\n\nevent: error\nid: 3\ndata: gone\n\n"
        );
    }

    /// SS2-c: an error that is not an HTTP exception shows `Internal server error` only.
    #[test]
    fn ss2_c_other_errors_are_hidden() {
        let secret = std::io::Error::other("database password is hunter2");
        let items = vec![Ok(event("a")), Err(secret.into())];
        let (_, text) = read_all(run(Reply::sse(Script::ending(items))).unwrap());
        assert_eq!(
            text,
            "id: 1\ndata: a\n\nevent: error\nid: 2\ndata: Internal server error\n\n"
        );
    }

    /// An error at the first poll of a stream that has several items still ends the response before any event.
    #[test]
    fn empty_stream_is_a_successful_response() {
        let (head, text) = read_all(run(Reply::sse(Script::ending(Vec::new()))).unwrap());
        assert_eq!((head.status.as_u16(), text.as_str()), (200, ""));
    }

    /// SS3: dropping the response drops the stream, also after the first events were sent.
    #[test]
    fn ss3_dropping_the_body_drops_the_stream() {
        let stream = Script {
            items: VecDeque::from([Ok(event("a")), Ok(event("b"))]),
            ends: false,
            dropped: Arc::default(),
        };
        let dropped = stream.dropped.clone();
        let reply = run(Reply::sse(stream)).unwrap();
        let mut body = reply.into_http(StatusCode::OK).unwrap().into_body();
        let frame = run(body.frame()).unwrap().unwrap();
        assert_eq!(frame.into_data().unwrap(), "id: 1\ndata: a\n\n");
        let frame = run(body.frame()).unwrap().unwrap();
        assert_eq!(frame.into_data().unwrap(), "id: 2\ndata: b\n\n");
        assert!(!dropped.load(Ordering::SeqCst));
        drop(body);
        assert!(dropped.load(Ordering::SeqCst));
    }

    /// SS4: interceptors see a reply without data, `map_data` fails, and a header they add is kept.
    #[test]
    fn ss4_interceptors_see_a_complete_response() {
        let reply = run(Reply::sse(Script::ending(vec![Ok(event("a"))]))).unwrap();
        assert!(!reply.is_data());
        let marked = reply.with_header(
            http::header::HeaderName::from_static("x-trace"),
            HeaderValue::from_static("7"),
        );
        let mapped = Reply::sse(Script::ending(Vec::new()));
        assert!(run(mapped).unwrap().map_data(|value| value).is_err());
        let (head, text) = read_all(marked);
        assert_eq!(head.headers["x-trace"], "7");
        assert_eq!(head.headers["content-type"], "text/event-stream");
        assert_eq!(text, "id: 1\ndata: a\n\n");
    }

    /// Events without an id are numbered from 1 per stream, an explicit id does not advance the counter, and the
    /// `error` event is numbered like the others.
    #[test]
    fn automatic_ids_count_per_stream() {
        let items = || {
            vec![
                Ok(event("a")),
                Ok(event("b").id("x")),
                Ok(event("c")),
                Err(NotFoundException::new("gone").into()),
            ]
        };
        let expected = "id: 1\ndata: a\n\nid: x\ndata: b\n\nid: 2\ndata: c\n\n\
                        event: error\nid: 3\ndata: gone\n\n";
        for _ in 0..2 {
            let (_, text) = read_all(run(Reply::sse(Script::ending(items()))).unwrap());
            assert_eq!(text, expected);
        }
    }

    /// The status of the route applies, also when it is not 200.
    #[test]
    fn the_route_status_applies() {
        let reply = run(Reply::sse(Script::ending(Vec::new()))).unwrap();
        let response = reply.into_http(StatusCode::CREATED).unwrap();
        assert_eq!(response.status(), 201);
    }
}

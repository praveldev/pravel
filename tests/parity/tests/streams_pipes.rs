//! Pipes (PP), server-sent events and files (SS) and HTTPS (SM4) of pravel 0.6, with macros, through the Axum
//! platform.
//!
//! NestJS 12.7.4 is the reference. The pipes were run as `ParseArrayPipe` and `DefaultValuePipe` of
//! `@nestjs/common` (`pipes/parse-array.pipe.js`, `pipes/default-value.pipe.js`); the event stream and the file
//! answers were run in a real Nest application (`core/router/sse-stream.js` for the text of the events,
//! `common/file-stream/streamable-file.js` and `platform-express/adapters/express-adapter.js` for files).
//!
//! Every test creates its own application and runs on its own thread, so the journal of `record` is its own. Files
//! have a name of their own, with the process id in it, and sockets use port 0.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    collections::VecDeque,
    net::SocketAddr,
    path::PathBuf,
    pin::Pin,
    sync::Arc as StdArc,
    task::{Context, Poll},
    time::Duration,
};

use futures_core::Stream;
use pravel::{
    DefaultValuePipe, HttpsOptions, MessageEvent, ParseArrayPipe, ShutdownHandle, StreamableFile,
    prelude::*,
};
use pravel_parity::*;
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
    task::JoinHandle,
};
use tokio_rustls::TlsConnector;

// ---------------------------------------------------------------------------------------------------------------
// PP: pipes
// ---------------------------------------------------------------------------------------------------------------

/// Routes that read a value through `DefaultValuePipe` and `ParseArrayPipe`.
#[injectable]
struct PipesController;

#[controller("pipes")]
impl PipesController {
    /// PP1-a: the page defaults to 1, then is parsed.
    #[get("page")]
    fn page(&self, #[query("page", DefaultValuePipe::new(1), ParseIntPipe)] page: i64) -> i64 {
        page
    }

    /// PP1-b: a flag whose default is true.
    #[get("flag")]
    fn flag(
        &self,
        #[query("flag", DefaultValuePipe::new(true), DeserializePipe::<bool>::new())] flag: bool,
    ) -> bool {
        flag
    }

    /// PP1-b: a text whose default is a word; the empty text is a value.
    #[get("name")]
    fn name(
        &self,
        #[query("name", DefaultValuePipe::new("anon"), DeserializePipe::<String>::new())]
        name: String,
    ) -> String {
        name
    }

    /// PP1-c: the handler changes the copy of the default that it got.
    #[get("list")]
    fn list(
        &self,
        #[query("ids", DefaultValuePipe::new(vec![1, 2]), DeserializePipe::<Vec<i64>>::new())]
        mut ids: Vec<i64>,
    ) -> Vec<i64> {
        ids.push(3);
        ids
    }

    /// PP2-a: the array of strings.
    #[get("array")]
    fn array(&self, #[query("ids", ParseArrayPipe::new())] ids: Value) -> Value {
        ids
    }

    /// PP2-e: the array may be missing.
    #[get("array_optional")]
    fn array_optional(
        &self,
        #[query("ids", ParseArrayPipe::new().optional())] ids: Value,
    ) -> Value {
        ids
    }

    /// PP2-b: the array of integers.
    #[get("ints")]
    fn ints(
        &self,
        #[query("ids", ParseArrayPipe::new().items::<i64>())] ids: Vec<i64>,
    ) -> Vec<i64> {
        ids
    }

    /// PP2-e: the array of integers may be missing.
    #[get("ints_optional")]
    fn ints_optional(
        &self,
        #[query("ids", ParseArrayPipe::new().items::<i64>().optional())] ids: Vec<i64>,
    ) -> Vec<i64> {
        ids
    }

    /// PP2-c: the array of strings stays text.
    #[get("strings")]
    fn strings(
        &self,
        #[query("ids", ParseArrayPipe::new().items::<String>())] ids: Vec<String>,
    ) -> Vec<String> {
        ids
    }

    /// PP2-f: the separator is a semicolon.
    #[get("semicolon")]
    fn semicolon(&self, #[query("ids", ParseArrayPipe::new().separator(";"))] ids: Value) -> Value {
        ids
    }

    /// PP2-g: the array comes from a field of the body.
    #[post("body")]
    fn body(&self, #[body("ids", ParseArrayPipe::new().items::<i64>())] ids: Vec<i64>) -> Vec<i64> {
        ids
    }

    /// PP2-g: the array of strings from a field of the body.
    #[post("body_text")]
    fn body_text(&self, #[body("ids", ParseArrayPipe::new())] ids: Value) -> Value {
        ids
    }
}

/// Serves the routes above.
#[module(controllers = [PipesController])]
struct PipesModule;

/// Sends a GET request and returns the status and the JSON body.
async fn get_json(router: &axum::Router, uri: &str) -> (u16, serde_json::Value) {
    call("GET", uri).send(router).await.json()
}

/// Returns the message of the 400 answer of `uri`, and fails the test when the status is not 400.
async fn bad_request(router: &axum::Router, uri: &str) -> String {
    let (status, body) = get_json(router, uri).await;
    assert_eq!(status, 400, "{uri}: {body}");
    body["message"].as_str().unwrap().to_owned()
}

/// PP1-a (NestJS probe `pipes`, `DefaultValuePipe`): a missing page is 1, a given one is parsed.
#[tokio::test]
async fn pp1_a_a_missing_value_is_the_default() {
    let router = serve::<PipesModule>().await;
    assert_eq!(get_json(&router, "/pipes/page").await, (200, json!(1)));
    assert_eq!(
        get_json(&router, "/pipes/page?page=5").await,
        (200, json!(5))
    );
}

/// PP1-b (probe `pipes`: `0`, `false` and `""` pass `DefaultValuePipe` unchanged): only a missing value is replaced.
#[tokio::test]
async fn pp1_b_a_value_that_is_falsy_is_kept() {
    let router = serve::<PipesModule>().await;
    assert_eq!(
        get_json(&router, "/pipes/page?page=0").await,
        (200, json!(0))
    );
    assert_eq!(get_json(&router, "/pipes/flag").await, (200, json!(true)));
    assert_eq!(
        get_json(&router, "/pipes/flag?flag=false").await,
        (200, json!(false))
    );
    assert_eq!(
        call("GET", "/pipes/name").send(&router).await.plain(),
        (200, "anon")
    );
    assert_eq!(
        call("GET", "/pipes/name?name=").send(&router).await.plain(),
        (200, "")
    );
}

/// PP1-c (probe `pipes`: an array default is copied on every call): the handler changes its copy, and the next
/// request gets the default as it was.
#[tokio::test]
async fn pp1_c_the_default_is_copied() {
    let router = serve::<PipesModule>().await;
    for _ in 0..2 {
        assert_eq!(
            get_json(&router, "/pipes/list").await,
            (200, json!([1, 2, 3]))
        );
    }
    assert_eq!(get_json(&router, "/pipes/list?ids=1").await.0, 400);
}

/// PP2-a (probe `pipes`: `"a,b"` gives `["a","b"]`).
#[tokio::test]
async fn pp2_a_text_is_split() {
    let router = serve::<PipesModule>().await;
    assert_eq!(
        get_json(&router, "/pipes/array?ids=a,b").await,
        (200, json!(["a", "b"]))
    );
}

/// PP2-b (probe `pipes`, items Number: `"1,2"` gives `[1,2]`): integers from a list and from a repeated key.
#[tokio::test]
async fn pp2_b_integers() {
    let router = serve::<PipesModule>().await;
    assert_eq!(
        get_json(&router, "/pipes/ints?ids=1,2").await,
        (200, json!([1, 2]))
    );
    assert_eq!(
        get_json(&router, "/pipes/ints?ids=1&ids=2").await,
        (200, json!([1, 2]))
    );
}

/// PP2-c (probe `pipes`, items String keeps the strings).
#[tokio::test]
async fn pp2_c_strings_stay_text() {
    let router = serve::<PipesModule>().await;
    assert_eq!(
        get_json(&router, "/pipes/strings?ids=1,x").await,
        (200, json!(["1", "x"]))
    );
}

/// PP2-d (probe `pipes`: `"1,x,3"` is 400 `[1] item must be a number`, `""` is `[0] ...`): the first bad element
/// stops the pipe and its index starts the message. Only the index is the same; the rest of the text is the
/// message of Rust's parser (a deviation of the wording that spec PP-R3 allows).
#[tokio::test]
async fn pp2_d_the_index_of_the_bad_element() {
    let router = serve::<PipesModule>().await;
    assert!(
        bad_request(&router, "/pipes/ints?ids=1,x,3")
            .await
            .starts_with("[1] ")
    );
    assert!(
        bad_request(&router, "/pipes/ints?ids=")
            .await
            .starts_with("[0] ")
    );
    assert!(
        bad_request(&router, "/pipes/ints?ids=x,y")
            .await
            .starts_with("[0] ")
    );
}

/// PP2-e (probe `pipes`: nil is 400 `Validation failed (parsable array expected)`; with `optional` it passes): a
/// missing value with and without `optional`; with items the optional value is an empty list (a deviation, because
/// the handler cannot get `undefined`).
#[tokio::test]
async fn pp2_e_a_missing_value() {
    let router = serve::<PipesModule>().await;
    let message = "Validation failed (parsable array expected)";
    assert_eq!(bad_request(&router, "/pipes/array").await, message);
    assert_eq!(bad_request(&router, "/pipes/ints").await, message);
    // A `null` answer is an empty body, as `res.json(null)` of Express is for a handler that returns nothing.
    let optional = call("GET", "/pipes/array_optional").send(&router).await;
    assert_eq!(optional.plain(), (200, ""));
    assert_eq!(
        get_json(&router, "/pipes/ints_optional").await,
        (200, json!([]))
    );
}

/// PP2-f (probe `pipes`, separator `;`): the separator is the one that was set and no other.
#[tokio::test]
async fn pp2_f_the_separator() {
    let router = serve::<PipesModule>().await;
    assert_eq!(
        get_json(&router, "/pipes/semicolon?ids=a;b").await,
        (200, json!(["a", "b"]))
    );
    assert_eq!(
        get_json(&router, "/pipes/semicolon?ids=a,b").await,
        (200, json!(["a,b"]))
    );
}

/// PP2-g (probe `pipes`: a number or an object is 400 with the same message; an array of strings with items Number
/// gives `[1,2]`): a body field.
#[tokio::test]
async fn pp2_g_a_body_field() {
    let router = serve::<PipesModule>().await;
    let message = "Validation failed (parsable array expected)";
    for body in [r#"{"ids":5}"#, r#"{"ids":{"a":1}}"#, "{}"] {
        let answer = call("POST", "/pipes/body").json(body).send(&router).await;
        let (status, json) = answer.json();
        assert_eq!(
            (status, json["message"].as_str()),
            (400, Some(message)),
            "{body}"
        );
    }
    let numbers = call("POST", "/pipes/body")
        .json(r#"{"ids":["1","2"]}"#)
        .send(&router)
        .await;
    assert_eq!(numbers.json(), (201, json!([1, 2])));
    let numbers = call("POST", "/pipes/body")
        .json(r#"{"ids":[1,2]}"#)
        .send(&router)
        .await;
    assert_eq!(numbers.json(), (201, json!([1, 2])));
    let text = call("POST", "/pipes/body_text")
        .json(r#"{"ids":"a,b"}"#)
        .send(&router)
        .await;
    assert_eq!(text.json(), (201, json!(["a", "b"])));
}

/// PP2-h (probe `pipes`: `" a, b "` gives `["a"," b"]`): the whole string is trimmed, the parts are not.
#[tokio::test]
async fn pp2_h_only_the_whole_string_is_trimmed() {
    let router = serve::<PipesModule>().await;
    let answer = get_json(&router, "/pipes/array?ids=%20a,%20b%20").await;
    assert_eq!(answer, (200, json!(["a", " b"])));
}

/// A route that reads one argument of each kind, behind a global `DefaultValuePipe`.
#[injectable]
struct EverywhereController;

#[controller("everywhere")]
impl EverywhereController {
    /// Answers the four arguments: path, query, field of the body, and a computed value that is always missing.
    #[post(":id")]
    fn all(
        &self,
        #[param("id")] id: String,
        #[query("q")] q: String,
        #[body("b")] b: String,
        #[custom(custom(|_| Ok(Option::<String>::None)))] c: Value,
    ) -> Value {
        json!([id, q, b, c])
    }
}

/// Serves the route above with a global default of `d`.
#[module(
    controllers = [EverywhereController],
    providers = [{ provide: APP_PIPE, use_value: DefaultValuePipe::new("d") }],
)]
struct EverywhereModule;

/// PP3: a global `DefaultValuePipe` fills every missing argument, in a path, a query, a body and a custom
/// argument alike, and leaves the arguments that have a value.
#[tokio::test]
async fn pp3_a_global_default_applies_to_every_kind() {
    let router = serve::<EverywhereModule>().await;
    let bare = call("POST", "/everywhere/7").json("{}").send(&router).await;
    assert_eq!(bare.json(), (201, json!(["7", "d", "d", "d"])));
    let full = call("POST", "/everywhere/7?q=x")
        .json(r#"{"b":"y"}"#)
        .send(&router)
        .await;
    assert_eq!(full.json(), (201, json!(["7", "x", "y", "d"])));
}

// ---------------------------------------------------------------------------------------------------------------
// SS: server-sent events and files
// ---------------------------------------------------------------------------------------------------------------

thread_local! {
    /// Woken when a [`Script`] of this thread is dropped.
    static DROPPED: StdArc<Notify> = StdArc::new(Notify::new());
}

/// A stream of events that a test writes down: it gives its items in order, then ends or waits for ever.
struct Script {
    items: VecDeque<Result<MessageEvent>>,
    waits: bool,
}

impl Script {
    /// A stream that ends after its items.
    fn finite(items: Vec<Result<MessageEvent>>) -> Self {
        Self {
            items: items.into(),
            waits: false,
        }
    }

    /// A stream that waits for ever after its items, like a feed with no more news.
    fn waiting(items: Vec<Result<MessageEvent>>) -> Self {
        Self {
            items: items.into(),
            waits: true,
        }
    }
}

impl Stream for Script {
    type Item = Result<MessageEvent>;

    /// Gives the next item. Ends, or stays pending without a waker, when there are none.
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.items.pop_front() {
            Some(item) => Poll::Ready(Some(item)),
            None if self.waits => Poll::Pending,
            None => Poll::Ready(None),
        }
    }
}

impl Drop for Script {
    /// Records that the stream was dropped and wakes whoever waits for it.
    fn drop(&mut self) {
        record("stream dropped");
        DROPPED.with(|signal| signal.notify_one());
    }
}

/// Makes an event from a value. Fails when the value cannot be serialized.
fn event(data: impl serde::Serialize) -> Result<MessageEvent> {
    MessageEvent::new(data)
}

/// Routes that stream events.
#[injectable]
struct EventsController;

#[controller("events")]
impl EventsController {
    /// SS1-a: three events with every field.
    #[sse("three")]
    async fn three(&self) -> Result<Reply> {
        let events = vec![
            Ok(event("one")?
                .id("a")
                .event_type("greeting")
                .retry(Duration::from_millis(1500))),
            event(json!({"n": 2})),
            Ok(event("x")?.event_type("ping")),
        ];
        Reply::sse(Script::finite(events)).await
    }

    /// SS1-b: data with a line break, a string, an object.
    #[sse("lines")]
    async fn lines(&self) -> Result<Reply> {
        let events = vec![event("a\nb"), event("plain"), event(json!({"k": [1, 2]}))];
        Reply::sse(Script::finite(events)).await
    }

    /// SS2-a: the first item is an error.
    #[sse("first_error")]
    async fn first_error(&self) -> Result<Reply> {
        record("handler");
        let items = vec![Err(NotFoundException::new("nothing").into())];
        Reply::sse(Script::finite(items)).await
    }

    /// SS2-b: an error after two events.
    #[sse("late_error")]
    async fn late_error(&self) -> Result<Reply> {
        let items = vec![
            event(1),
            event(2),
            Err(BadRequestException::new("late").into()),
        ];
        Reply::sse(Script::finite(items)).await
    }

    /// SS2-c: an error that is not an HTTP exception, after one event.
    #[sse("plain_error")]
    async fn plain_error(&self) -> Result<Reply> {
        let items = vec![event(1), Err(std::io::Error::other("secret").into())];
        Reply::sse(Script::finite(items)).await
    }

    /// SS-R2: the status is the route's.
    #[sse("created")]
    #[http_code(StatusCode::CREATED)]
    async fn created(&self) -> Result<Reply> {
        Reply::sse(Script::finite(vec![event(1)])).await
    }
}

/// Serves the routes above.
#[module(controllers = [EventsController])]
struct EventsModule;

/// SS1-a (NestJS probe `sse`: field order `event`, `id`, `retry`, `data`; the id counter moves only for an event
/// without an id; headers of `core/router/sse-stream.js:103-115`): the exact text and the headers.
#[tokio::test]
async fn ss1_a_the_text_and_the_headers_of_events() {
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/three").send(&router).await;
    assert_eq!(
        answer.plain(),
        (
            200,
            "event: greeting\nid: a\nretry: 1500\ndata: one\n\nid: 1\ndata: {\"n\":2}\n\nevent: ping\nid: 2\ndata: x\n\n"
        )
    );
    for (name, value) in [
        ("content-type", "text/event-stream"),
        ("connection", "keep-alive"),
        (
            "cache-control",
            "private, no-cache, no-store, must-revalidate, max-age=0, no-transform",
        ),
        ("pragma", "no-cache"),
        ("expires", "0"),
        ("x-accel-buffering", "no"),
    ] {
        assert_eq!(answer.header(name), Some(value), "{name}");
    }
}

/// SS1-a, a recorded deviation (NestJS probe `sse`: every NestJS body starts with `"\n"`, written when `SseStream`
/// commits the headers): the body of pravel starts with the first event and has no blank line before it. A client
/// of the event stream ignores that line, so what it sees is the same. This test asserts what pravel does.
#[tokio::test]
async fn ss1_a_the_stream_opens_with_the_first_event() {
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/three").send(&router).await;
    assert!(
        answer.text().starts_with("event: greeting\n"),
        "{:?}",
        answer.text()
    );
}

/// SS1-b (NestJS `sse-stream.js:3-30`, the data is split at line breaks; a string is sent as it is; an object as
/// JSON): the shape of the data.
#[tokio::test]
async fn ss1_b_the_shape_of_the_data() {
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/lines").send(&router).await;
    let expected =
        "id: 1\ndata: a\ndata: b\n\nid: 2\ndata: plain\n\nid: 3\ndata: {\"k\":[1,2]}\n\n";
    assert_eq!(answer.plain(), (200, expected));
}

/// SS-R2: the status is the route's.
#[tokio::test]
async fn ss_r2_the_status_of_the_route() {
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/created").send(&router).await;
    assert_eq!(answer.status, 201);
    assert_eq!(answer.header("content-type"), Some("text/event-stream"));
}

/// SS2-a (NestJS probe `sse`: an error at the first poll is a 404 through the filters): the answer is the JSON of
/// the exception, and the handler ran once.
#[tokio::test]
async fn ss2_a_a_first_error_is_an_ordinary_error() {
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/first_error").send(&router).await;
    assert_eq!(
        answer.json(),
        (
            404,
            json!({"message": "nothing", "error": "Not Found", "statusCode": 404})
        )
    );
    assert_eq!(take_journal(), ["handler", "stream dropped"]);
}

/// Serves the events with a global filter.
#[module(
    controllers = [EventsController],
    providers = [{ provide: APP_FILTER, use_class: Step<'F', 1> }],
)]
struct FilteredEventsModule;

/// SS2-a: the filters see the first error, and an error after the first event does not reach them.
#[tokio::test]
async fn ss2_a_the_first_error_reaches_the_filters() {
    let router = serve::<FilteredEventsModule>().await;
    let answer = call("GET", "/events/first_error").send(&router).await;
    assert_eq!(answer.plain().1, "filter F1");
    assert_eq!(take_journal(), ["handler", "stream dropped", "filter F1"]);
    let late = call("GET", "/events/late_error").send(&router).await;
    assert_eq!(late.status, 200);
    assert!(!take_journal().contains(&"filter F1".to_owned()));
}

/// SS2-b (NestJS probe `sse`, `err_after`: the error event takes the next id and carries the message of the
/// exception): two events, an `error` event, the end.
#[tokio::test]
async fn ss2_b_an_error_after_two_events() {
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/late_error").send(&router).await;
    let expected = "id: 1\ndata: 1\n\nid: 2\ndata: 2\n\nevent: error\nid: 3\ndata: late\n\n";
    assert_eq!(answer.plain(), (200, expected));
}

/// SS2-c (NestJS probe `sse`, `err_plain`: `data: Internal server error`): the client does not see the message of
/// an error that is not an HTTP exception, and the framework logs it as an error.
#[tokio::test]
async fn ss2_c_an_error_that_is_not_http() {
    let log = Log::new();
    let _recorder = Recorder::install(&log);
    let router = serve::<EventsModule>().await;
    let answer = call("GET", "/events/plain_error").send(&router).await;
    let expected = "id: 1\ndata: 1\n\nevent: error\nid: 2\ndata: Internal server error\n\n";
    assert_eq!(answer.plain(), (200, expected));
    let errors: Vec<_> = log
        .events()
        .into_iter()
        .filter(|line| line.starts_with("ERROR"))
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("secret"), "{errors:?}");
}

/// An interceptor that turns the data of the reply into other data, as `map` does in NestJS.
#[injectable]
struct MapInterceptor;

impl Interceptor for MapInterceptor {
    /// Records whether the reply holds data, then maps it. Fails when it does not.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let reply = next.handle().await?;
        record(format!("is_data {}", reply.is_data()));
        reply.map_data(|value| value)
    }
}

/// An interceptor that adds a header to the reply.
#[injectable]
struct HeaderInterceptor;

impl Interceptor for HeaderInterceptor {
    /// Sets `x-seen` on the reply and returns it.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let reply = next.handle().await?;
        Ok(reply.with_header(
            HeaderName::from_static("x-seen"),
            HeaderValue::from_static("yes"),
        ))
    }
}

/// Routes with an interceptor in front of a stream or a file.
#[injectable]
struct InterceptedController;

#[controller("intercepted")]
impl InterceptedController {
    /// SS4: an event stream under an interceptor that maps the data.
    #[sse("map")]
    #[use_interceptors(MapInterceptor)]
    async fn map(&self) -> Result<Reply> {
        Reply::sse(Script::finite(vec![event(1)])).await
    }

    /// SS4: an event stream under an interceptor that sets a header, and one that records.
    #[sse("header")]
    #[use_interceptors(HeaderInterceptor, Step<'I', 1>)]
    async fn header(&self) -> Result<Reply> {
        record("handler");
        Reply::sse(Script::finite(vec![event(1)])).await
    }

    /// SS4: a file under an interceptor that sets a header.
    #[get("file")]
    #[use_interceptors(HeaderInterceptor)]
    fn file(&self) -> StreamableFile {
        StreamableFile::new("bytes")
    }
}

/// Serves the routes above.
#[module(controllers = [InterceptedController])]
struct InterceptedModule;

/// SS4 and SS-R3: an interceptor sees a reply that is not data, so `map_data` fails with an error that is not an
/// HTTP exception, and the client gets a 500.
#[tokio::test]
async fn ss4_a_map_data_on_a_stream_fails() {
    let router = serve::<InterceptedModule>().await;
    let answer = call("GET", "/intercepted/map").send(&router).await;
    let (status, body) = answer.json();
    assert_eq!((status, body["statusCode"].clone()), (500, json!(500)));
    assert_eq!(take_journal(), ["is_data false", "stream dropped"]);
}

/// SS4: a header from an interceptor is on the event stream and on the file, and the interceptor of the stream
/// ends before the stream does (L3: the handler had already returned).
#[tokio::test]
async fn ss4_b_a_header_from_an_interceptor() {
    let router = serve::<InterceptedModule>().await;
    let stream = call("GET", "/intercepted/header").send(&router).await;
    assert_eq!(stream.header("x-seen"), Some("yes"));
    assert_eq!(stream.header("content-type"), Some("text/event-stream"));
    assert_eq!(stream.plain().1, "id: 1\ndata: 1\n\n");
    assert_eq!(
        take_journal(),
        ["before I1", "handler", "after I1", "stream dropped"]
    );
    let file = call("GET", "/intercepted/file").send(&router).await;
    assert_eq!(file.header("x-seen"), Some("yes"));
    assert_eq!(file.plain(), (200, "bytes"));
}

/// A stream that waits for ever behind an interceptor, to be dropped by a client that leaves.
#[injectable]
struct LiveController;

#[controller("live")]
impl LiveController {
    /// SS3: one event, then silence.
    #[sse("feed")]
    #[use_interceptors(Step<'I', 1>)]
    async fn feed(&self) -> Result<Reply> {
        record("handler");
        Reply::sse(Script::waiting(vec![event("first")])).await
    }
}

/// Serves the route above.
#[module(controllers = [LiveController])]
struct LiveModule;

/// An application that listens on a socket.
struct Live {
    address: SocketAddr,
    handle: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

impl Live {
    /// Starts serving `app` on port 0 of the loopback address.
    async fn start<M: Module>(mut app: App<M, AxumAdapter>) -> Self {
        app.init().await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        Self {
            address: listener.local_addr().unwrap(),
            handle: app.shutdown_handle(),
            task: tokio::spawn(app.listen(listener)),
        }
    }

    /// Stops the application and waits until `listen` returns.
    async fn stop(self) {
        self.handle.shutdown();
        within("listen returns", self.task).await.unwrap().unwrap();
    }
}

/// SS3 and SS-R5 (NestJS: a closed client unsubscribes the producer): a client reads the first event and leaves,
/// and the stream is dropped. The interceptor in front of the route had finished before.
#[tokio::test]
async fn ss3_a_client_that_leaves_drops_the_stream() {
    let live = Live::start(launch::<LiveModule>().await).await;
    let mut client = connect(live.address, "/live/feed").await;
    let mut received = String::new();
    let mut chunk = [0_u8; 1024];
    while !received.contains("data: first\n\n") {
        let count = within("first event", client.read(&mut chunk))
            .await
            .unwrap();
        assert!(
            count > 0,
            "the server closed before the first event: {received:?}"
        );
        received.push_str(&String::from_utf8_lossy(&chunk[..count]));
    }
    assert!(received.starts_with("HTTP/1.1 200"), "{received}");
    assert!(received.contains("text/event-stream"), "{received}");
    assert_eq!(take_journal(), ["before I1", "handler", "after I1"]);
    drop(client);
    let dropped = DROPPED.with(StdArc::clone);
    within("stream dropped", dropped.notified()).await;
    assert_eq!(take_journal(), ["stream dropped"]);
    live.stop().await;
}

/// SS3 (NestJS probe `sse3`: `app.close()` with a client still on an event stream does not finish, and the
/// producer is not unsubscribed): a server that is asked to stop waits for the stream, up to the shutdown timeout of
/// the application, then returns and leaves the stream running. The client has not been cut off.
#[tokio::test]
async fn ss3_b_shutdown_waits_for_a_stream() {
    let mut app = launch::<LiveModule>().await;
    app.set_shutdown_timeout(Some(Duration::from_millis(200)));
    let live = Live::start(app).await;
    let mut client = connect(live.address, "/live/feed").await;
    let mut chunk = [0_u8; 1024];
    let count = within("first event", client.read(&mut chunk))
        .await
        .unwrap();
    assert!(count > 0);
    live.stop().await;
    assert!(!take_journal().contains(&"stream dropped".to_owned()));
}

/// The path of a file that a test owns, with the process id in its name so that two runs do not meet.
fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("pravel-parity-{}-{name}", std::process::id()))
}

/// The size of the file of SS5-a: 200 KiB, more than three chunks of 64 KiB.
const BIG: usize = 200 * 1024;

/// Bytes of the file of SS5-a: a pattern that shows a chunk that is lost or repeated.
fn pattern() -> Vec<u8> {
    (0..BIG)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect()
}

/// Routes that send files.
#[injectable]
struct FilesController;

#[controller("files")]
impl FilesController {
    /// SS5-a: a file of 200 KiB, from disk.
    #[get("big")]
    async fn big(&self) -> Result<StreamableFile> {
        let file = tokio::fs::File::open(temp_file("big")).await?;
        Ok(StreamableFile::from_file(file).await)
    }

    /// SS5-a: a file that no test writes.
    #[get("missing")]
    async fn missing(&self) -> Result<StreamableFile> {
        let file = tokio::fs::File::open(temp_file("missing")).await?;
        Ok(StreamableFile::from_file(file).await)
    }

    /// SS5-b: bytes with a type and a disposition.
    #[get("csv")]
    fn csv(&self) -> StreamableFile {
        StreamableFile::new("a,b\n1,2\n")
            .content_type(HeaderValue::from_static("text/csv"))
            .disposition(HeaderValue::from_static(
                "attachment; filename=\"cats.csv\"",
            ))
    }

    /// SS5-b: bytes with nothing else, and a status of the route.
    #[post("created")]
    fn created(&self) -> StreamableFile {
        StreamableFile::new("made")
    }

    /// SS5-b: bytes with a length that the caller gave.
    #[get("sized")]
    fn sized(&self) -> StreamableFile {
        StreamableFile::new("abcd").length(4)
    }
}

/// Serves the routes above.
#[module(controllers = [FilesController])]
struct FilesModule;

/// SS5-a (NestJS probe `file`: the answer carries the bytes and `application/octet-stream`; the file stream of
/// NestJS has no `Content-Length` and is chunked, pravel sends the length of the file because it knows it, which is
/// the spec's choice): the bytes are the bytes of the file, in order.
#[tokio::test]
async fn ss5_a_a_file_from_disk() {
    let path = temp_file("big");
    tokio::fs::write(&path, pattern()).await.unwrap();
    let router = serve::<FilesModule>().await;
    let answer = call("GET", "/files/big").send(&router).await;
    tokio::fs::remove_file(&path).await.unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.len(), BIG);
    assert!(answer.body[..] == pattern()[..], "the bytes differ");
    assert_eq!(answer.header("content-length"), Some("204800"));
    assert_eq!(
        answer.header("content-type"),
        Some("application/octet-stream")
    );
}

/// SS5-a: a file that does not exist is an error of the handler, not a panic.
#[tokio::test]
async fn ss5_a_a_missing_file_is_an_error() {
    let router = serve::<FilesModule>().await;
    let answer = call("GET", "/files/missing").send(&router).await;
    assert_eq!(answer.status, 500);
}

/// SS5-b (NestJS probe `file`: `{ type, disposition, length }` are the headers; the default type is
/// `application/octet-stream`; the status of the route is kept): the headers that were set.
#[tokio::test]
async fn ss5_b_the_headers_of_a_file() {
    let router = serve::<FilesModule>().await;
    let csv = call("GET", "/files/csv").send(&router).await;
    assert_eq!(csv.plain(), (200, "a,b\n1,2\n"));
    assert_eq!(csv.header("content-type"), Some("text/csv"));
    assert_eq!(
        csv.header("content-disposition"),
        Some("attachment; filename=\"cats.csv\"")
    );
    assert_eq!(csv.header("content-length"), Some("8"));
    let made = call("POST", "/files/created").send(&router).await;
    assert_eq!(made.plain(), (201, "made"));
    assert_eq!(
        made.header("content-type"),
        Some("application/octet-stream")
    );
    let sized = call("GET", "/files/sized").send(&router).await;
    assert_eq!(sized.header("content-length"), Some("4"));
}

/// SS5-c (NestJS probe `file`: HEAD gives the headers and an empty body): the same headers as GET, no bytes.
#[tokio::test]
async fn ss5_c_head_on_a_file() {
    let router = serve::<FilesModule>().await;
    let get = call("GET", "/files/csv").send(&router).await;
    let head = call("HEAD", "/files/csv").send(&router).await;
    assert_eq!((head.status.as_u16(), head.body.len()), (200, 0));
    for name in ["content-type", "content-disposition", "content-length"] {
        assert_eq!(head.header(name), get.header(name), "{name}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// SM4: HTTPS
// ---------------------------------------------------------------------------------------------------------------

/// The certificate of the fixture of `pravel-platform-axum`, for test use only.
const CERT: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/platform-axum/tests/fixtures/localhost-cert.pem"
));

/// The private key of the fixture.
const KEY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/platform-axum/tests/fixtures/localhost-key.pem"
));

/// A route that records its calls.
#[injectable]
struct SecureController;

#[controller("secure")]
impl SecureController {
    /// Answers `secure` and records the call.
    #[get]
    fn hit(&self) -> &'static str {
        record("handler");
        "secure"
    }
}

/// Serves the route above.
#[module(controllers = [SecureController])]
struct SecureModule;

/// Builds a client that trusts the fixture certificate and offers `http/1.1`.
fn connector() -> TlsConnector {
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(CERT) {
        roots.add(certificate.unwrap()).unwrap();
    }
    #[allow(deprecated)]
    let provider = StdArc::new(rustls::crypto::ring::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    TlsConnector::from(StdArc::new(config))
}

/// Starts the secure application with the fixture certificate.
async fn start_secure() -> Live {
    let mut app = launch::<SecureModule>().await;
    app.set_https_options(HttpsOptions::from_pem(CERT, KEY));
    Live::start(app).await
}

/// SM4-a (through `App::set_https_options` and `listen`): a client that trusts the certificate gets the answer of
/// the handler over TLS.
#[tokio::test]
async fn sm4_a_a_request_over_tls() {
    let live = start_secure().await;
    let stream = TcpStream::connect(live.address).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let mut stream = within("handshake", connector().connect(name, stream))
        .await
        .unwrap();
    let request = "GET /secure HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n";
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    // The server may end the stream without a close notice; what was read is the answer.
    let _ = within("answer", stream.read_to_end(&mut answer)).await;
    let answer = String::from_utf8_lossy(&answer).into_owned();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("secure"), "{answer}");
    assert_eq!(take_journal(), ["handler"]);
    live.stop().await;
}

/// SM4-b: plain HTTP on the TLS port is closed without an answer, no handler runs, and the server keeps serving.
#[tokio::test]
async fn sm4_b_plain_http_on_the_tls_port() {
    let live = start_secure().await;
    let mut stream = TcpStream::connect(live.address).await.unwrap();
    stream
        .write_all(b"GET /secure HTTP/1.1\r\nhost: x\r\n\r\n")
        .await
        .unwrap();
    let mut bytes = Vec::new();
    // A reset instead of a close is the same refusal.
    let _ = within("the server closes", stream.read_to_end(&mut bytes)).await;
    assert!(!String::from_utf8_lossy(&bytes).contains("200"));
    assert!(take_journal().is_empty());
    let tls = TcpStream::connect(live.address).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    assert!(
        within("handshake", connector().connect(name, tls))
            .await
            .is_ok()
    );
    live.stop().await;
}

/// SM4-d (SM-R10): a certificate that is not PEM makes `listen` fail with `AppError::Listen`, and the error names
/// HTTPS and the certificate. The application never serves.
#[tokio::test]
async fn sm4_d_an_invalid_certificate() {
    let mut app = launch::<SecureModule>().await;
    app.set_https_options(HttpsOptions::from_pem("not a certificate", KEY));
    app.init().await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let error = within("listen", app.listen(listener)).await.unwrap_err();
    let AppError::Listen { source, .. } = &error else {
        panic!("expected a listen error, got {error:?}");
    };
    assert!(source.to_string().contains("HTTPS certificate"), "{source}");
    assert!(take_journal().is_empty());
}

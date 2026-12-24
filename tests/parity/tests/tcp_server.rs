//! The TCP server, read and written with plain sockets: rules WF1, WF2, TS3 and TS4.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/microservices/helpers/json-socket.ts` and
//! `helpers/tcp-socket.ts` (framing: the length counts UTF-16 units, `const length = messageData.length`),
//! `server/server-tcp.ts` (`maxConcurrentMessages`). The frames of WF1 follow the packets the NestJS client writes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use pravel::{Route, prelude::*};
use pravel_parity::*;
use serde_json::{Value as Json, json};
use tokio::sync::mpsc;

/// A controller named `x` with the given routes.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("x")
}

/// Message handler `echo` that answers with its payload.
fn echo() -> Route<TestController> {
    message_pattern("echo")
        .params((payload(),))
        .handler(|_: Arc<TestController>, data: Value| async { Ok::<_, Exception>(data) })
}

/// WF1: a request written by hand, as NestJS writes it, is answered; the answer is a frame with the length of
/// its text. The expected answer is `{"id":"1","response":3,"isDisposed":true}`, 41 units.
#[tokio::test]
async fn wf1_a_golden_request() {
    let sum = message_pattern("sum")
        .params((payload().to::<Vec<i64>>(),))
        .handler(|_: Arc<TestController>, numbers: Vec<i64>| async move {
            Ok::<_, Exception>(numbers.iter().sum::<i64>())
        });
    let service = serve_routes(controller().route(sum)).await;
    let mut raw = service.raw().await;
    raw.write(r#"39#{"data":[1,2],"id":"1","pattern":"sum"}"#)
        .await;
    let frame = raw.read_wire().await;
    assert_eq!(frame.prefix, "41");
    assert_eq!(
        frame.json(),
        json!({ "id": "1", "response": 3, "isDisposed": true })
    );
    service.stop().await.unwrap();
}

/// WF1: an event written by hand, without an `id`, runs its handler and is not answered. The event is 32 units.
#[tokio::test]
async fn wf1_a_golden_event() {
    let (seen, mut received) = mpsc::unbounded_channel();
    let handler = event_pattern("ev").params((payload(),)).handler(
        move |_: Arc<TestController>, data: Value| {
            seen.send(data).unwrap();
            async { Ok::<_, Exception>(()) }
        },
    );
    let service = serve_routes(controller().route(handler).route(echo())).await;
    let mut raw = service.raw().await;
    raw.write(r#"32#{"data":{"id":1},"pattern":"ev"}"#).await;
    assert_eq!(
        within("the event", received.recv()).await,
        Some(json!({ "id": 1 }))
    );
    // The next frame on the connection is the answer to the request, not to the event.
    raw.send(&request(json!("echo"), json!(7))).await;
    assert_eq!(raw.read_packet().await, response(json!(7)));
    service.stop().await.unwrap();
}

/// WF2: the length counts UTF-16 units, not bytes or characters, in both directions. The request without data
/// is 38 units and the answer 43 units; each payload adds its number of units.
#[tokio::test]
async fn wf2_a_length_counts_utf16_units() {
    let service = serve_routes(controller().route(echo())).await;
    let mut raw = service.raw().await;
    // (payload, UTF-16 units, UTF-8 bytes)
    for (text, units, bytes) in [("é", 1, 2), ("漢", 1, 3), ("😀", 2, 4), ("aé漢😀", 5, 10)]
    {
        assert_eq!((text.encode_utf16().count(), text.len()), (units, bytes));
        let packet = format!(r#"{{"pattern":"echo","data":"{text}","id":"x1"}}"#);
        raw.write(format!("{}#{packet}", 38 + units)).await;
        let frame = raw.read_wire().await;
        assert_eq!(frame.prefix, (43 + units).to_string(), "{text}");
        assert_eq!(frame.json(), response(json!(text)));
    }
    service.stop().await.unwrap();
}

/// WF2: a frame that arrives one byte at a time gives the same answer.
#[tokio::test]
async fn wf2_b_one_byte_at_a_time() {
    let service = serve_routes(controller().route(echo())).await;
    let mut raw = service.raw().await;
    for byte in frame(&request(json!("echo"), json!("é😀"))) {
        raw.write([byte]).await;
    }
    assert_eq!(raw.read_packet().await, response(json!("é😀")));
    service.stop().await.unwrap();
}

/// WF2: three frames in one write give three answers; a frame and a half give one answer, and the second
/// when its rest arrives.
#[tokio::test]
async fn wf2_c_several_frames_and_a_half() {
    let service = serve_routes(controller().route(echo())).await;
    let mut raw = service.raw().await;
    let packet = |id: &str, data: Json| json!({ "pattern": "echo", "data": data, "id": id });
    let three: Vec<u8> = ["a", "b", "c"]
        .iter()
        .flat_map(|id| frame(&packet(id, json!(1))))
        .collect();
    raw.write(three).await;
    let mut ids: Vec<String> = Vec::new();
    for _ in 0..3 {
        ids.push(raw.read_packet().await["id"].as_str().unwrap().to_owned());
    }
    ids.sort();
    assert_eq!(ids, ["a", "b", "c"]);

    let (first, second) = (frame(&packet("d", json!(1))), frame(&packet("e", json!(2))));
    let (head, tail) = second.split_at(second.len() / 2);
    raw.write([first.as_slice(), head].concat()).await;
    assert_eq!(raw.read_packet().await["id"], "d");
    raw.write(tail).await;
    assert_eq!(
        raw.read_packet().await,
        json!({ "id": "e", "response": 2, "isDisposed": true })
    );
    service.stop().await.unwrap();
}

/// WF2: a sender that counts bytes instead of units announces too many for text with a two-byte character. The
/// server then reads into the next frame, finds no valid packet and closes the connection without answering.
#[tokio::test]
async fn wf2_d_length_in_bytes_closes_the_connection() {
    let service = serve_routes(controller().route(echo())).await;
    let mut raw = service.raw().await;
    let packet = r#"{"pattern":"echo","data":"é","id":"x1"}"#;
    let bytes = packet.len();
    assert_eq!(bytes, packet.encode_utf16().count() + 1);
    raw.write(format!("{bytes}#{packet}")).await;
    raw.send(&request(json!("echo"), json!(1))).await;
    assert_eq!(raw.read_until_closed().await, Vec::<Json>::new());
    // The server still serves others.
    assert_eq!(
        service.ask(json!("echo"), json!(2)).await,
        response(json!(2))
    );
    service.stop().await.unwrap();
}

/// How many handlers of the test run now and at most.
#[derive(Default)]
struct Running {
    now: AtomicUsize,
    most: AtomicUsize,
}

/// Message handler `slow` that counts itself in `running`, waits at `gate` and answers with its payload.
fn waiting(gate: &Gate, running: &Arc<Running>) -> Route<TestController> {
    let (gate, running) = (gate.clone(), running.clone());
    message_pattern("slow").params((payload(),)).handler(
        move |_: Arc<TestController>, data: Value| {
            let (gate, running) = (gate.clone(), running.clone());
            async move {
                let now = running.now.fetch_add(1, Ordering::SeqCst) + 1;
                running.most.fetch_max(now, Ordering::SeqCst);
                gate.pass().await;
                running.now.fetch_sub(1, Ordering::SeqCst);
                Ok::<_, Exception>(data)
            }
        },
    )
}

/// Message handler `ping` that answers `"pong"` at once.
fn ping() -> Route<TestController> {
    message_pattern("ping").handler(|_: Arc<TestController>| async { Ok::<_, Exception>("pong") })
}

/// A request for `slow` with the id `r<number>` and the number as payload.
fn slow_request(number: u32) -> Json {
    json!({ "pattern": "slow", "data": number, "id": format!("r{number}") })
}

/// Reads `count` answers and returns their payloads in sorted order.
async fn payloads(raw: &mut Raw, count: usize) -> Vec<u64> {
    let mut found = Vec::new();
    for _ in 0..count {
        let packet = raw.read_packet().await;
        let number = packet["response"].as_u64().unwrap();
        assert_eq!(
            packet["id"],
            format!("r{number}"),
            "the id belongs to the payload"
        );
        found.push(number);
    }
    found.sort_unstable();
    found
}

/// TS3: at most `max_concurrent_messages` messages of one connection run at a time; the others wait, and all are
/// answered after the release.
#[tokio::test]
async fn ts3_a_limit_of_two() {
    let (gate, running) = (Gate::default(), Arc::new(Running::default()));
    let routes = controller().route(waiting(&gate, &running)).route(ping());
    let service = start_service(
        routes_setup(routes),
        |server| server.max_concurrent_messages(2),
        |_| {},
    )
    .await;
    let mut raw = service.raw().await;
    for number in 1..=4 {
        raw.send(&slow_request(number)).await;
    }
    gate.reached(2).await;
    // Another connection has its own limit. Its answer shows that the server had its turn to start more.
    assert_eq!(
        service.ask(json!("ping"), Json::Null).await,
        response(json!("pong"))
    );
    assert_eq!(running.now.load(Ordering::SeqCst), 2);
    gate.open(4);
    assert_eq!(payloads(&mut raw, 4).await, [1, 2, 3, 4]);
    assert_eq!(running.most.load(Ordering::SeqCst), 2);
    service.stop().await.unwrap();
}

/// TS3: a limit of 0 works like 1 (NestJS lifts the limit instead).
#[tokio::test]
async fn ts3_b_zero_is_one() {
    let (gate, running) = (Gate::default(), Arc::new(Running::default()));
    let routes = controller().route(waiting(&gate, &running)).route(ping());
    let service = start_service(
        routes_setup(routes),
        |server| server.max_concurrent_messages(0),
        |_| {},
    )
    .await;
    let mut raw = service.raw().await;
    for number in 1..=2 {
        raw.send(&slow_request(number)).await;
    }
    gate.reached(1).await;
    assert_eq!(
        service.ask(json!("ping"), Json::Null).await,
        response(json!("pong"))
    );
    assert_eq!(running.now.load(Ordering::SeqCst), 1);
    gate.open(2);
    assert_eq!(payloads(&mut raw, 2).await, [1, 2]);
    assert_eq!(running.most.load(Ordering::SeqCst), 1);
    service.stop().await.unwrap();
}

/// TS4: answers are written in the order in which the handlers finish: a fast request sent after a slow one is
/// answered first, with its own id.
#[tokio::test]
async fn ts4_a_fast_answer_first() {
    let (gate, running) = (Gate::default(), Arc::new(Running::default()));
    let routes = controller().route(waiting(&gate, &running)).route(ping());
    let service = serve_routes(routes).await;
    let mut raw = service.raw().await;
    raw.send(&slow_request(1)).await;
    gate.reached(1).await;
    raw.send(&json!({ "pattern": "ping", "data": null, "id": "fast" }))
        .await;
    assert_eq!(
        raw.read_packet().await,
        json!({ "id": "fast", "response": "pong", "isDisposed": true })
    );
    gate.open(1);
    assert_eq!(payloads(&mut raw, 1).await, [1]);
    service.stop().await.unwrap();
}

/// TS4: when the client disconnects while a handler waits, the handler still runs to its end.
#[tokio::test]
async fn ts4_b_handler_completes_after_disconnect() {
    let (finished, mut done) = mpsc::unbounded_channel();
    let gate = Gate::default();
    let waiting = {
        let gate = gate.clone();
        message_pattern("slow").handler(move |_: Arc<TestController>| {
            let (gate, finished) = (gate.clone(), finished.clone());
            async move {
                gate.pass().await;
                finished.send("completed").unwrap();
                Ok::<_, Exception>(())
            }
        })
    };
    let service = serve_routes(controller().route(waiting)).await;
    let mut raw = service.raw().await;
    raw.send(&request(json!("slow"), Json::Null)).await;
    gate.reached(1).await;
    drop(raw);
    gate.open(1);
    assert_eq!(within("the handler", done.recv()).await, Some("completed"));
    service.stop().await.unwrap();
}

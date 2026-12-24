//! Request bodies that arrive in parts while readers come and go: scenarios A1-k to A1-n, P4-d, P4-e, P7-h,
//! and the message of P7-i.
//!
//! A dropped read stands for a timeout. It is polled once with the first part available, so the tests do not
//! depend on time. NestJS has no equivalent: body-parser reads the whole body before the pipeline starts.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{future::pending, pin::pin, sync::Arc};

use pravel::{Route, prelude::*};
use pravel_parity::*;
use serde_json::json;

/// First and second part of the body, and both together.
const PARTS: [&str; 3] = ["[1,", "2]", "[1,2]"];

/// Sends a POST request to a route on `/`. The second part of the body follows once a task has reached the gate.
async fn send_in_parts(route: Route<TestController>, gate: &Gate) -> Answer {
    let router = router(ControllerBuilder::new("").route(route)).await;
    let (request, mut sender) = call("POST", "/").build_streamed(PARTS[0]).await;
    let rest = async {
        gate.reached(1).await;
        gate.open(1);
        // Nobody listens any more when the body was given up; the answer shows that.
        let _ = sender.send_data(PARTS[1].into()).await;
        drop(sender);
    };
    let answer = async { tokio::join!(send(&router, request), rest).0 };
    within("answer to a body sent in parts", answer).await
}

/// Returns the raw body as text.
async fn read(ctx: &ExecutionContext) -> Result<String> {
    let bytes = ctx.switch_to_http()?.get_request().bytes().await?;
    Ok(String::from_utf8(bytes.to_vec())?)
}

/// A1: two simultaneous reads of one body both get all of it.
#[tokio::test]
async fn a1_k_simultaneous_reads() {
    let gate = Gate::default();
    let reached = gate.clone();
    let route = RouteBuilder::post("").params((context(),)).handler(
        move |_: Arc<TestController>, ctx: ExecutionContext| {
            let gate = reached.clone();
            async move {
                let (first, second, ()) = tokio::join!(read(&ctx), read(&ctx), gate.pass());
                Ok::<_, Exception>(json!([first?, second?]))
            }
        },
    );
    let answer = send_in_parts(route, &gate).await;
    assert_eq!(answer.json(), (201, json!([PARTS[2], PARTS[2]])));
}

/// A1: when the task that polled the body last goes away, another reading task is still woken.
#[tokio::test]
async fn a1_l_last_reader_is_dropped() {
    let gate = Gate::default();
    let reached = gate.clone();
    let route = RouteBuilder::post("").params((context(),)).handler(
        move |_: Arc<TestController>, ctx: ExecutionContext| {
            let gate = reached.clone();
            async move {
                let (kept, dropped) = (Gate::default(), Gate::default());
                let (reader, waiting) = (ctx.clone(), kept.clone());
                let first = tokio::spawn(async move {
                    let mut read = pin!(read(&reader));
                    let early = poll_once(read.as_mut()).await;
                    waiting.open(1);
                    match early {
                        Some(result) => result,
                        None => read.await,
                    }
                });
                kept.opened().await;
                let waiting = dropped.clone();
                let second = tokio::spawn(async move {
                    let mut read = pin!(read(&ctx));
                    let _early = poll_once(read.as_mut()).await;
                    waiting.open(1);
                    pending::<()>().await;
                });
                dropped.opened().await;
                second.abort();
                assert!(second.await.unwrap_err().is_cancelled());
                gate.pass().await;
                first.await?
            }
        },
    );
    let answer = send_in_parts(route, &gate).await;
    assert_eq!(answer.plain(), (201, PARTS[2]));
}

/// B3: reading a body that the application took is a server mistake: a generic 500 without details.
#[tokio::test]
async fn a1_m_taken_body() {
    let taking = guard(|ctx| {
        let body = ctx.switch_to_http()?.get_request().take_body();
        Ok(body.is_some())
    });
    let route = RouteBuilder::post("")
        .use_guards(taking)
        .params((body(),))
        .handler(|_: Arc<TestController>, body: Value| async { Ok::<_, Exception>(body) });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let answer = call("POST", "/").json("[1]").send(&router).await;
    let body = json!({ "statusCode": 500, "message": "Internal server error" });
    assert_eq!(answer.json(), (500, body));
}

/// A1: a body of which a dropped read has consumed a part cannot be taken, and can still be read whole.
#[tokio::test]
async fn a1_n_take_after_partial_read() {
    let gate = Gate::default();
    let reached = gate.clone();
    let route = RouteBuilder::post("").params((context(),)).handler(
        move |_: Arc<TestController>, ctx: ExecutionContext| {
            let gate = reached.clone();
            async move {
                let early = poll_once(pin!(read(&ctx))).await;
                let taken = ctx.switch_to_http()?.get_request().take_body();
                gate.pass().await;
                let body = read(&ctx).await?;
                Ok::<_, Exception>(json!([early.is_some(), taken.is_some(), body]))
            }
        },
    );
    let answer = send_in_parts(route, &gate).await;
    assert_eq!(answer.json(), (201, json!([false, false, PARTS[2]])));
}

/// Builds a route with a body argument whose handler records its call and returns the body.
fn recording_route(interceptor: impl Interceptor, log: &Log) -> Route<TestController> {
    let log = log.clone();
    RouteBuilder::post("")
        .use_interceptors(interceptor)
        .params((body(),))
        .handler(move |_: Arc<TestController>, body: Value| {
            log.push("handler");
            async { Ok::<_, Exception>(body) }
        })
}

/// P4.2: after a `handle()` that was dropped halfway through the body, the next one gets the whole body.
#[tokio::test]
async fn p4_d_retry_after_dropped_handle() {
    let (gate, log) = (Gate::default(), Log::new());
    let reached = gate.clone();
    let retrying = interceptor(move |_, next| {
        let gate = reached.clone();
        Box::pin(async move {
            let early = poll_once(next.handle().as_mut()).await;
            assert!(early.is_none());
            gate.pass().await;
            next.handle().await
        })
    });
    let answer = send_in_parts(recording_route(retrying, &log), &gate).await;
    assert_eq!(answer.json(), (201, json!([1, 2])));
    assert_eq!(log.events(), ["handler"]);
}

/// P4.2: the same holds while the first `handle()` future still exists but is not polled.
#[tokio::test]
async fn p4_e_retry_beside_idle_handle() {
    let (gate, log) = (Gate::default(), Log::new());
    let reached = gate.clone();
    let retrying = interceptor(move |_, next| {
        let gate = reached.clone();
        Box::pin(async move {
            let mut idle = next.handle();
            assert!(poll_once(idle.as_mut()).await.is_none());
            gate.pass().await;
            let result = next.handle().await;
            drop(idle);
            result
        })
    });
    let answer = send_in_parts(recording_route(retrying, &log), &gate).await;
    assert_eq!(answer.json(), (201, json!([1, 2])));
    assert_eq!(log.events(), ["handler"]);
}

/// Filter that answers with the request body.
struct EchoBody(Gate);

impl ExceptionFilter for EchoBody {
    type Exception = RequestTimeoutException;

    /// Lets the rest of the body arrive, then reads it. Fails when the body cannot be read.
    async fn catch(&self, _: &RequestTimeoutException, host: &ArgumentsHost) -> Result<Reply> {
        self.0.pass().await;
        let bytes = host.switch_to_http()?.get_request().bytes().await?;
        Ok(Reply::data(String::from_utf8(bytes.to_vec())?))
    }
}

/// P7: a filter can read the whole body after the handler's read was dropped by a timeout.
#[tokio::test]
async fn p7_h_filter_reads_body() {
    let gate = Gate::default();
    let expiring = interceptor(|_, next| {
        Box::pin(async move {
            let early = poll_once(next.handle().as_mut()).await;
            early.unwrap_or(Err(RequestTimeoutException::default().into()))
        })
    });
    let route = RouteBuilder::post("")
        .use_filters(EchoBody(gate.clone()))
        .use_interceptors(expiring)
        .params((body(),))
        .handler(|_: Arc<TestController>, body: Value| async { Ok::<_, Exception>(body) });
    let answer = send_in_parts(route, &gate).await;
    assert_eq!(answer.plain(), (408, PARTS[2]));
}

/// P7-i (rule P7.4): the default answer to an undecodable path parameter does not show internal parameter names.
#[tokio::test]
async fn p7_i_undecodable_parameter_message() {
    let route = RouteBuilder::get(":id")
        .params((param("id"),))
        .handler(|_: Arc<TestController>, id: Value| async { Ok::<_, Exception>(id) });
    let router = router(ControllerBuilder::new("").route(route)).await;
    let answer = call("GET", "/%E0%A4%A").send(&router).await;
    let body = json!({
        "message": "Failed to decode the path parameters",
        "error": "Bad Request",
        "statusCode": 400,
    });
    assert_eq!(answer.json(), (400, body));
}

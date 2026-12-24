//! Handlers of events: rules EP1 and EP3.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/microservices/server/server.ts` (`handleEvent`, and the
//! message of a missing event handler in `packages/microservices/constants.ts`). An event is a packet without `id`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_parity::*;
use serde_json::{Value as Json, json};
use tokio::sync::{Barrier, mpsc};

/// A controller named `x` with the given routes.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("x")
}

/// A raw event for `pattern`: a packet without an `id`.
fn event(pattern: impl Into<Json>, data: Json) -> Json {
    json!({ "pattern": pattern.into(), "data": data })
}

/// Waits until `lines` are logged at `level`, giving the application the turn between looks.
async fn logged(log: &Log, level: &str) -> Vec<String> {
    let found = async {
        loop {
            let lines: Vec<_> = log
                .events()
                .into_iter()
                .filter(|line| line.starts_with(level))
                .collect();
            if !lines.is_empty() {
                return lines;
            }
            tokio::task::yield_now().await;
        }
    };
    within("a log line", found).await
}

/// EP1: a handler that fails and one that panics do not stop the third, and the connection keeps working.
/// The three wait for each other at a barrier, which also shows that they run at the same time.
#[tokio::test]
async fn ep1_b_failing_handlers_do_not_stop_the_others() {
    let barrier = Arc::new(Barrier::new(3));
    let (done, mut finished) = mpsc::unbounded_channel();
    let failing = {
        let barrier = barrier.clone();
        event_pattern("ev").handler(move |_: Arc<TestController>| {
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                Err::<(), Exception>(InternalServerErrorException::new("fails").into())
            }
        })
    };
    let panicking = {
        let barrier = barrier.clone();
        event_pattern("ev").handler(move |_: Arc<TestController>| {
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                panic!("boom");
                #[allow(unreachable_code)]
                Ok::<_, Exception>(())
            }
        })
    };
    let completing = event_pattern("ev").handler(move |_: Arc<TestController>| {
        let (barrier, done) = (barrier.clone(), done.clone());
        async move {
            barrier.wait().await;
            done.send("third done").unwrap();
            Ok::<_, Exception>(())
        }
    });
    let fine = message_pattern("fine").handler(Log::new().handler());
    let routes = controller()
        .route(failing)
        .route(panicking)
        .route(completing)
        .route(fine);
    let service = serve_routes(routes).await;
    let mut raw = service.raw().await;
    raw.send(&event("ev", json!(1))).await;
    assert_eq!(
        within("third handler", finished.recv()).await,
        Some("third done")
    );
    raw.send(&json!({ "pattern": "fine", "data": null, "id": "x1" }))
        .await;
    let answer = raw.read_packet().await;
    assert_eq!(
        answer,
        json!({ "id": "x1", "response": "ok", "isDisposed": true })
    );
    service.stop().await.unwrap();
}

/// Pipe that adds a key to an object payload.
struct Tag(&'static str);

impl PipeTransform for Tag {
    type Output = Value;

    /// Sets the key to `true` in the payload and returns it.
    async fn transform(&self, mut value: Value, _: &ArgumentMetadata) -> Result<Value> {
        if let Some(object) = value.as_object_mut() {
            object.insert(self.0.to_owned(), json!(true));
        }
        Ok(value)
    }
}

/// EP1: every handler of an event gets its own copy of the data, so a pipe of one does not change what the other
/// sees.
#[tokio::test]
async fn ep1_c_each_handler_has_its_own_copy() {
    let (seen, mut received) = mpsc::unbounded_channel();
    let handler = |name: &'static str| {
        let seen = seen.clone();
        event_pattern("ev")
            .params((payload().pipe(Tag(name)),))
            .handler(move |_: Arc<TestController>, data: Value| {
                seen.send((name, data)).unwrap();
                async { Ok::<_, Exception>(()) }
            })
    };
    let service = serve_routes(controller().route(handler("a")).route(handler("b"))).await;
    let mut raw = service.raw().await;
    raw.send(&event("ev", json!({ "x": 1 }))).await;
    let mut both = vec![
        within("first handler", received.recv()).await.unwrap(),
        within("second handler", received.recv()).await.unwrap(),
    ];
    both.sort_by_key(|(name, _)| *name);
    assert_eq!(
        both,
        [
            ("a", json!({ "x": 1, "a": true })),
            ("b", json!({ "x": 1, "b": true }))
        ]
    );
    service.stop().await.unwrap();
}

/// EP3: an event without a handler is logged as an error with the pattern cut after 256 characters, and the
/// connection still works.
#[tokio::test]
async fn ep3_a_event_without_handler_is_logged_and_cut() {
    let logs = Log::new();
    let _guard = Recorder::install(&logs);
    let fine = message_pattern("fine").handler(Log::new().handler());
    let service = serve_routes(controller().route(fine)).await;
    let mut raw = service.raw().await;
    raw.send(&event("a".repeat(10_000), Json::Null)).await;
    raw.send(&json!({ "pattern": "fine", "data": null, "id": "x1" }))
        .await;
    let answer = raw.read_packet().await;
    assert_eq!(
        answer,
        json!({ "id": "x1", "response": "ok", "isDisposed": true })
    );
    let errors = logged(&logs, "ERROR").await;
    let line = &errors[0];
    let prefix =
        "ERROR There is no matching event handler defined in the remote service. Event pattern: ";
    assert!(line.starts_with(prefix), "{line}");
    let shown = &line[prefix.len()..];
    assert!(
        shown.starts_with(&"a".repeat(256)),
        "the first 256 characters are shown"
    );
    assert!(
        shown.len() < 300,
        "the pattern is cut: {} characters",
        shown.len()
    );
    service.stop().await.unwrap();
}

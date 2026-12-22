//! Finds and runs the handlers of messages and events, whatever transport they came through.

use std::{borrow::Cow, collections::HashMap, sync::Arc};

use pravel_common::{
    ArgumentsHost, Exception, ExceptionBody, Reply, RpcException, RpcMessage, Value,
};
use pravel_core::{AppError, CompiledHandler, Pipeline};
use serde_json::json;
use tokio::task::JoinHandle;

use crate::{
    Pattern,
    handlers::Binding,
    pattern::{object_route_of_text, route_of},
    transport::HandlerKind,
};

/// What the caller of a request gets when no handler matches (rule MP7).
const NO_MESSAGE_HANDLER: &str =
    "There is no matching message handler defined in the remote service.";

/// What the caller gets for every error that is not an `RpcException` (rule RX2).
const INTERNAL_ERROR: &str = "Internal server error";

/// How many characters of a pattern a log message shows (rule EP3).
const LOGGED_PATTERN_CHARS: usize = 256;

/// How many characters of the text of an exception a log message shows (rule EP3).
const LOGGED_ERROR_CHARS: usize = 1024;

/// One handler, ready to run.
struct Entry {
    /// `Controller::method`, for logs.
    name: String,
    /// The route of its pattern, which `get_pattern` of the context returns.
    route: String,
    pipeline: Arc<Pipeline>,
}

/// The two sets of handlers (rule MP1) and the list of patterns.
struct Routes {
    messages: HashMap<String, Entry>,
    events: HashMap<String, Vec<Entry>>,
    patterns: Vec<(Pattern, HandlerKind)>,
}

/// Finds and runs the handlers of messages. Cloning copies one `Arc`.
#[derive(Clone)]
pub struct MessageRouter {
    routes: Arc<Routes>,
}

impl MessageRouter {
    /// Collects the handlers of one application. Fails with `InvalidHandler` for a pattern that is not a text, an
    /// object or a number, and for a second message handler of one pattern (rule MP4).
    pub(crate) fn new(handlers: Vec<CompiledHandler<Binding>>) -> Result<Self, AppError> {
        let mut messages: HashMap<String, Entry> = HashMap::new();
        let mut events: HashMap<String, Vec<Entry>> = HashMap::new();
        let mut patterns = Vec::new();
        for handler in handlers {
            let binding = handler.binding();
            let route = binding.pattern.route().to_owned();
            if !is_valid_pattern(binding.pattern.value()) {
                return Err(AppError::invalid_handler(
                    handler.name(),
                    "a pattern is a text or a JSON object",
                ));
            }
            let entry = Entry {
                name: handler.name().to_owned(),
                route: route.clone(),
                pipeline: handler.pipeline().clone(),
            };
            match binding.kind {
                HandlerKind::Message => {
                    if let Some(first) = messages.get(&route) {
                        return Err(AppError::invalid_handler(
                            entry.name,
                            format!(
                                "the pattern `{}` is already handled by `{}`",
                                shown(&route, LOGGED_PATTERN_CHARS),
                                first.name
                            ),
                        ));
                    }
                    patterns.push((binding.pattern.clone(), HandlerKind::Message));
                    messages.insert(route, entry);
                }
                HandlerKind::Event => {
                    let same = events.entry(route).or_default();
                    if same.is_empty() {
                        patterns.push((binding.pattern.clone(), HandlerKind::Event));
                    }
                    same.push(entry);
                }
            }
        }
        Ok(Self {
            routes: Arc::new(Routes {
                messages,
                events,
                patterns,
            }),
        })
    }

    /// Lists the patterns with handlers, each once per kind. A broker transport subscribes to them.
    pub fn patterns(&self) -> impl Iterator<Item = (&Pattern, HandlerKind)> {
        self.routes
            .patterns
            .iter()
            .map(|(pattern, kind)| (pattern, *kind))
    }

    /// Runs the handler of a request. `Ok` is its response, `Err` the error to send to the caller, already free of
    /// internal details. `context` is what `rpc_context` returns.
    /// The handler runs to completion even when this future is dropped.
    pub async fn request<T: Clone + Send + Sync + 'static>(
        &self,
        pattern: &Value,
        data: Value,
        context: T,
    ) -> Result<Value, Value> {
        let Some(entry) = find(&self.routes.messages, pattern) else {
            // Any peer can cause this, so it is no more than a debug message (rule MP7).
            if tracing::enabled!(tracing::Level::DEBUG) {
                tracing::debug!(
                    "no message handler for the pattern `{}`",
                    shown(&pattern_text(pattern), LOGGED_PATTERN_CHARS)
                );
            }
            return Err(Value::String(NO_MESSAGE_HANDLER.to_owned()));
        };
        match spawn_pipeline(entry, data, context).await {
            Ok(Ok(reply)) => reply.into_value().map_err(|error| {
                tracing::error!("the response of `{}` cannot be sent: {error}", entry.name);
                internal_error()
            }),
            Ok(Err(exception)) => Err(error_for_caller(&entry.name, &exception)),
            Err(error) => {
                log_lost(&entry.name, &error);
                Err(internal_error())
            }
        }
    }

    /// Runs every handler of an event and waits for all of them. Failures are logged. The outcome lets a broker
    /// transport refuse a message that was not handled; TCP ignores it.
    /// The handlers run to completion even when this future is dropped.
    pub async fn event<T: Clone + Send + Sync + 'static>(
        &self,
        pattern: &Value,
        data: Value,
        context: T,
    ) -> EventOutcome {
        let Some(entries) = find(&self.routes.events, pattern) else {
            tracing::error!(
                "There is no matching event handler defined in the remote service. Event pattern: {}",
                shown(&pattern_text(pattern), LOGGED_PATTERN_CHARS)
            );
            return EventOutcome::NoHandler;
        };
        // Every handler is started before any is awaited, and a dropped `JoinHandle` detaches its task.
        let running: Vec<(&Entry, JoinHandle<pravel_common::Result<Reply>>)> = entries
            .iter()
            .map(|entry| (entry, spawn_pipeline(entry, data.clone(), context.clone())))
            .collect();
        let mut outcome = EventOutcome::Handled;
        for (entry, task) in running {
            match task.await {
                Ok(Ok(_)) => {}
                Ok(Err(exception)) => {
                    log_exception("event handler", &entry.name, &exception);
                    outcome = EventOutcome::Failed;
                }
                Err(error) => {
                    log_lost(&entry.name, &error);
                    outcome = EventOutcome::Failed;
                }
            }
        }
        outcome
    }
}

/// What became of an event. `Failed` means that at least one handler failed; the others have run.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventOutcome {
    /// Every handler ran without an error.
    Handled,
    /// At least one handler failed or panicked.
    Failed,
    /// No handler is declared for the pattern.
    NoHandler,
}

/// Starts the pipeline of `entry` in a task of its own, which also gives the rules D1 and RX6 to every transport.
fn spawn_pipeline<T: Clone + Send + Sync + 'static>(
    entry: &Entry,
    data: Value,
    context: T,
) -> JoinHandle<pravel_common::Result<Reply>> {
    let pipeline = entry.pipeline.clone();
    let host = ArgumentsHost::rpc(RpcMessage::new(entry.route.clone(), data));
    host.set_extension(context);
    tokio::spawn(async move { pipeline.dispatch(host).await })
}

/// Logs a handler that panicked or whose task was cancelled.
fn log_lost(name: &str, error: &tokio::task::JoinError) {
    if error.is_panic() {
        tracing::error!("the handler `{name}` panicked");
    } else {
        tracing::error!("the handler `{name}` was cancelled");
    }
}

/// Finds the entry of a received pattern: by its route, and for a text that holds an object, by the route of that
/// object (rule MP3).
fn find<'a, T>(map: &'a HashMap<String, T>, pattern: &Value) -> Option<&'a T> {
    if let Value::String(text) = pattern {
        return map
            .get(text.as_str())
            .or_else(|| map.get(object_route_of_text(text)?.as_str()));
    }
    map.get(route_of(pattern).as_str())
}

/// Tells whether a pattern may have a handler: a non-empty text, an object or a number (rule MP4).
fn is_valid_pattern(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.is_empty(),
        Value::Object(_) | Value::Number(_) => true,
        Value::Null | Value::Bool(_) | Value::Array(_) => false,
    }
}

/// Returns the pattern as text: a string itself, the route of anything else.
fn pattern_text(pattern: &Value) -> Cow<'_, str> {
    match pattern {
        Value::String(text) => Cow::Borrowed(text.as_str()),
        other => Cow::Owned(route_of(other)),
    }
}

/// Prepares text that came from a peer for a log message (rule EP3): it is cut after `limit` characters, and control
/// characters are escaped, so that it cannot forge a line of the log. Looks at no more than `limit` characters.
pub(crate) fn shown(text: &str, limit: usize) -> String {
    let mut characters = text.chars();
    let mut out = String::new();
    for character in characters.by_ref().take(limit) {
        if character.is_control() {
            out.extend(character.escape_default());
        } else {
            out.push(character);
        }
    }
    if characters.next().is_some() {
        out.push_str("...");
    }
    out
}

/// Logs a failed handler once, with the text of its exception cut and escaped (rule EP3).
fn log_exception(what: &str, handler: &str, exception: &Exception) {
    tracing::error!(
        "the {what} `{handler}` failed: {}",
        shown(&exception.to_string(), LOGGED_ERROR_CHARS)
    );
}

/// The error of rule RX2.
fn internal_error() -> Value {
    json!({ "status": "error", "message": INTERNAL_ERROR })
}

/// Maps an exception no filter handled to what the caller receives (rules RX1 and RX2). Anything other than an
/// `RpcException` is logged and hidden.
fn error_for_caller(handler: &str, exception: &Exception) -> Value {
    match exception.downcast_ref::<RpcException>() {
        Some(rpc) => rpc_error(rpc),
        None => {
            log_exception("handler", handler, exception);
            internal_error()
        }
    }
}

/// Maps an `RpcException` to the `err` of the response (rule RX1).
fn rpc_error(exception: &RpcException) -> Value {
    match exception.get_error() {
        ExceptionBody::Json(value @ (Value::Object(_) | Value::Array(_))) => value.clone(),
        ExceptionBody::Json(other) => json!({ "status": "error", "message": other }),
        ExceptionBody::Message(message) => json!({ "status": "error", "message": message }),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::{
        Pattern,
        testing::{release, router_of_service, take_log},
    };

    /// Runs a request without a context of interest.
    async fn ask(router: &MessageRouter, pattern: Value, data: Value) -> Result<Value, Value> {
        router.request(&pattern, data, ()).await
    }

    /// MP1, MP3: lookup by the route, and by the object a text holds.
    #[tokio::test]
    async fn requests_are_found_by_their_route() {
        let (router, running) = router_of_service().await;
        let sum = ask(&router, json!("sum"), json!([1, 2, 3])).await;
        assert_eq!(sum, Ok(json!(6)));
        for pattern in [
            json!({"cmd": "sum", "role": "x"}),
            json!({"role": "x", "cmd": "sum"}),
            json!(r#"{"role":"x","cmd":"sum"}"#),
        ] {
            assert_eq!(ask(&router, pattern, Value::Null).await, Ok(json!(1)));
        }
        let patterns: Vec<_> = router
            .patterns()
            .map(|(pattern, kind)| (pattern.route().to_owned(), kind))
            .collect();
        assert_eq!(patterns.len(), 13);
        assert!(patterns.contains(&("sum".to_owned(), HandlerKind::Message)));
        assert!(patterns.contains(&("seen".to_owned(), HandlerKind::Event)));
        running.stop().await.unwrap();
    }

    /// MP7: an unknown pattern gets the text of NestJS, and an event pattern is no message pattern (MP1-b).
    #[tokio::test]
    async fn mp7_unknown_pattern() {
        let (router, running) = router_of_service().await;
        let expected = Err(json!(NO_MESSAGE_HANDLER));
        assert_eq!(ask(&router, json!("nothing"), Value::Null).await, expected);
        assert_eq!(ask(&router, json!("seen"), Value::Null).await, expected);
        assert_eq!(
            ask(&router, json!("{not json"), Value::Null).await,
            expected
        );
        assert!(take_log().is_empty());
        running.stop().await.unwrap();
    }

    /// RX1 and RX2: what the caller gets for each kind of failure, and nothing of an internal error.
    #[tokio::test]
    async fn rx_errors_for_the_caller() {
        let (router, running) = router_of_service().await;
        let hidden = Err(json!({"status": "error", "message": "Internal server error"}));
        assert_eq!(
            ask(&router, json!("rpc_text"), Value::Null).await,
            Err(json!({"status": "error", "message": "custom"}))
        );
        assert_eq!(
            ask(&router, json!("rpc_object"), Value::Null).await,
            Err(json!({"code": 7}))
        );
        assert_eq!(ask(&router, json!("io"), Value::Null).await, hidden);
        // A payload that does not fit its type is a `BadRequestException`, hidden like any other (RX2-b).
        assert_eq!(ask(&router, json!("sum"), json!("no")).await, hidden);
        // RX6: a panic gives the same error, and the next request is answered.
        assert_eq!(ask(&router, json!("panic"), Value::Null).await, hidden);
        assert_eq!(ask(&router, json!("echo"), json!(1)).await, Ok(json!(1)));
        running.stop().await.unwrap();
    }

    /// RX1: a number or `null` in an `RpcException` is wrapped, an array stays.
    #[test]
    fn rx1_wraps_values_that_are_no_object() {
        assert_eq!(
            rpc_error(&RpcException::new(json!(5))),
            json!({"status": "error", "message": 5})
        );
        assert_eq!(rpc_error(&RpcException::new(json!([1]))), json!([1]));
        assert_eq!(
            rpc_error(&RpcException::new(Value::Null)),
            json!({"status": "error", "message": null})
        );
    }

    /// D1: a handler whose caller gave up still runs to its end.
    #[tokio::test]
    async fn a_dropped_request_still_runs_the_handler() {
        let (router, running) = router_of_service().await;
        let waiting = tokio::time::timeout(
            Duration::from_millis(20),
            ask(&router, json!("gated"), json!(1)),
        )
        .await;
        assert!(waiting.is_err());
        release(1);
        // Another request is answered once the abandoned handler has finished: the gate had one permit.
        assert_eq!(ask(&router, json!("echo"), json!(2)).await, Ok(json!(2)));
        running.stop().await.unwrap();
    }

    /// EP1 and EP3: all handlers of an event run, events without handlers are logged, an event waits for its
    /// handlers, and a failing one is only logged.
    #[tokio::test]
    async fn events_run_their_handlers() {
        let (router, running) = router_of_service().await;
        router.event(&json!("seen"), json!({"id": 4}), ()).await;
        router.event(&json!("fails"), Value::Null, ()).await;
        router.event(&json!("nothing"), Value::Null, ()).await;
        // A message pattern is no event pattern.
        router.event(&json!("sum"), Value::Null, ()).await;
        assert_eq!(take_log(), ["seen 4", "fails"]);
        let pattern = json!("gated");
        let gated = router.event(&pattern, Value::Null, ());
        let mut gated = std::pin::pin!(gated);
        let early = tokio::time::timeout(Duration::from_millis(20), &mut gated).await;
        assert!(early.is_err(), "the event is done before its handler");
        release(1);
        gated.await;
        assert_eq!(take_log(), ["event done"]);
        running.stop().await.unwrap();
    }

    /// EP3: text from a peer is cut after the limit and its control characters are escaped.
    #[test]
    fn ep3_logged_text_is_cut_and_escaped() {
        let long = "p".repeat(10_000);
        assert_eq!(shown(&long, 256).len(), 259);
        assert_eq!(shown("short", 256), "short");
        assert_eq!(shown("é😀é", 2), "é😀...");
        assert_eq!(shown("a\nb\u{1b}[0m\r", 100), "a\\nb\\u{1b}[0m\\r");
        assert_eq!(shown("", 5), "");
    }

    /// EP3, MP7: a request without a handler is logged at DEBUG only, cut and escaped, and a wrong payload type is
    /// logged once with a text cut at 1024 characters, however large the payload.
    #[tokio::test]
    async fn ep3_what_reaches_the_log() {
        let (captured, _guard) = crate::test_log::Captured::install();
        let (router, running) = router_of_service().await;
        let forged = json!(format!(
            "x\n2026-12-22 ERROR forged line {}",
            "p".repeat(5000)
        ));
        let _ = ask(&router, forged, Value::Null).await;
        let _ = ask(&router, json!("sum"), json!("SECRET".repeat(700_000))).await;
        router
            .event(&json!("nothing\nforged"), Value::Null, ())
            .await;
        running.stop().await.unwrap();
        let events = captured.events();
        let missing: Vec<_> = events
            .iter()
            .filter(|(_, text)| text.contains("no message handler"))
            .collect();
        assert_eq!(missing.len(), 1, "{events:?}");
        assert_eq!(missing[0].0, tracing::Level::DEBUG);
        assert!(
            missing[0].1.len() < 400 && !missing[0].1.contains('\n'),
            "{}",
            missing[0].1
        );
        let failures: Vec<_> = events
            .iter()
            .filter(|(_, text)| text.contains("failed"))
            .collect();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].1.len() < 1300, "{}", failures[0].1.len());
        assert!(failures[0].1.contains("..."));
        let no_event: Vec<_> = events
            .iter()
            .filter(|(_, text)| text.contains("no matching event handler"))
            .collect();
        assert_eq!(no_event.len(), 1);
        assert_eq!(no_event[0].0, tracing::Level::ERROR);
        assert!(!no_event[0].1.contains('\n'), "{}", no_event[0].1);
    }

    /// The outcome of an event tells whether it was handled, failed or had no handler.
    #[tokio::test]
    async fn events_have_an_outcome() {
        let (router, running) = router_of_service().await;
        let outcome = |pattern: Value| {
            let router = router.clone();
            async move { router.event(&pattern, Value::Null, ()).await }
        };
        assert_eq!(outcome(json!("seen")).await, EventOutcome::Handled);
        assert_eq!(outcome(json!("fails")).await, EventOutcome::Failed);
        assert_eq!(outcome(json!("nothing")).await, EventOutcome::NoHandler);
        assert_eq!(outcome(json!("sum")).await, EventOutcome::NoHandler);
        running.stop().await.unwrap();
    }

    /// MP4: patterns that cannot be handled are refused.
    #[test]
    fn mp4_invalid_patterns() {
        for value in [json!([]), json!(null), json!(true), json!("")] {
            assert!(!is_valid_pattern(Pattern::from(value).value()));
        }
        for value in [json!(5), json!("x"), json!({"a": 1}), json!({})] {
            assert!(is_valid_pattern(Pattern::from(value).value()));
        }
    }
}

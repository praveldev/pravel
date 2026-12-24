//! Errors of message handlers as the caller sees them: rules RX1 to RX4 and RX7.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/microservices/exceptions/base-rpc-exception-filter.ts`,
//! `packages/microservices/exceptions/rpc-exception.ts` and `packages/microservices/context/rpc-context-creator.ts`.
//! The frames written in the golden tests were captured from a running NestJS 12.7.4 service on 2026-12-22, for
//! the request `{"pattern":..,"data":..,"id":"x1"}`. Packets are compared as parsed JSON, the prefix literally.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{io, sync::Arc};

use pravel::{Route, TransportTrigger, prelude::*};
use pravel_parity::*;
use serde_json::{Value as Json, json};

/// A controller named `x` with the given routes.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("x")
}

/// Finishes a route with a handler that always fails with the exception made by `make`.
fn fail_with<E: Into<Exception> + Send + 'static>(
    route: RouteBuilder<(), TransportTrigger>,
    make: impl Fn() -> E + Send + Sync + 'static,
) -> Route<TestController> {
    route.handler(move |_: Arc<TestController>| {
        let error = make();
        async move { Err::<(), E>(error) }
    })
}

/// A message handler `p` that fails with the exception made by `make`.
fn failing<E: Into<Exception> + Send + 'static>(
    make: impl Fn() -> E + Send + Sync + 'static,
) -> Route<TestController> {
    fail_with(message_pattern("p"), make)
}

/// Sends the request for `p`, reads the answer frame and returns it.
async fn frame_of(service: &Service) -> Frame {
    let mut raw = service.raw().await;
    raw.send(&request(json!("p"), Json::Null)).await;
    raw.read_wire().await
}

/// RX1: an `RpcException` from a text is sent as `{"status":"error","message":..}`. The frame is that of NestJS,
/// byte for byte in its prefix.
#[tokio::test]
async fn rx1_a_golden_text() {
    let service = serve_routes(controller().route(failing(|| RpcException::new("bad")))).await;
    let frame = frame_of(&service).await;
    assert_eq!(frame.prefix, "70");
    let expected = r#"{"err":{"status":"error","message":"bad"},"isDisposed":true,"id":"x1"}"#;
    assert_eq!(
        frame.json(),
        serde_json::from_str::<Json>(expected).unwrap()
    );
    service.stop().await.unwrap();
}

/// RX1: an `RpcException` from an object is sent unchanged. The frame is that of NestJS, byte for byte in its prefix.
#[tokio::test]
async fn rx1_a_golden_object() {
    let route = failing(|| RpcException::new(ExceptionBody::Json(json!({ "code": 7, "m": "x" }))));
    let service = serve_routes(controller().route(route)).await;
    let frame = frame_of(&service).await;
    assert_eq!(frame.prefix, "54");
    let expected = r#"{"err":{"code":7,"m":"x"},"isDisposed":true,"id":"x1"}"#;
    assert_eq!(
        frame.json(),
        serde_json::from_str::<Json>(expected).unwrap()
    );
    service.stop().await.unwrap();
}

/// RX2: `NotFoundException` and an ordinary error reach the caller as "Internal server error", as in NestJS 12.7.4.
#[tokio::test]
async fn rx2_b_golden_internal_error() {
    let routes = controller()
        .route(
            message_pattern("http").handler(|_: Arc<TestController>| async {
                Err::<(), _>(NotFoundException::new("nope"))
            }),
        )
        .route(
            message_pattern("plain").handler(|_: Arc<TestController>| async {
                Err::<(), _>(io::Error::other("secret"))
            }),
        );
    let service = serve_routes(routes).await;
    for pattern in ["http", "plain"] {
        let mut raw = service.raw().await;
        raw.send(&request(json!(pattern), Json::Null)).await;
        let frame = raw.read_wire().await;
        assert_eq!(frame.json(), internal_error(), "{pattern}");
        assert_eq!(frame.prefix, utf16_len(&frame.text).to_string());
        assert!(
            !frame.text.contains("secret") && !frame.text.contains("nope"),
            "{}",
            frame.text
        );
    }
    service.stop().await.unwrap();
}

/// Filter that gives the caller the message of an HTTP exception (the `HttpToRpcFilter` of the 0.3 design).
struct HttpToRpcFilter;

impl ExceptionFilter for HttpToRpcFilter {
    type Exception = HttpException;

    /// Fails with the matching `RpcException`, which the transport sends.
    async fn catch(&self, exception: &HttpException, _host: &ArgumentsHost) -> Result<Reply> {
        Err(RpcException::new(exception.to_string()).into())
    }
}

/// RX2-c: a filter that converts HTTP exceptions makes the message of the exception reach the caller.
#[tokio::test]
async fn rx2_c_http_to_rpc_filter() {
    let route = failing(|| NotFoundException::new("no such cat"));
    let service = start_service(
        routes_setup(controller().route(route)),
        |server| server,
        |app| {
            app.use_global_filters(HttpToRpcFilter);
        },
    )
    .await;
    let answer = service.ask(json!("p"), Json::Null).await;
    assert_eq!(
        answer,
        failure(json!({ "status": "error", "message": "no such cat" }))
    );
    service.stop().await.unwrap();
}

/// RX3-a: a filter that returns `Ok` answers with a normal response, whatever the status of its reply.
#[tokio::test]
async fn rx3_a_filter_answers() {
    let conflict =
        filter(|_: &Exception, _| Ok(Reply::data("handled").with_status(StatusCode::CONFLICT)));
    let route = message_pattern("p").use_filters(conflict);
    let route = fail_with(route, || InternalServerErrorException::new("broken"));
    let service = serve_routes(controller().route(route)).await;
    assert_eq!(
        service.ask(json!("p"), Json::Null).await,
        response(json!("handled"))
    );
    service.stop().await.unwrap();
}

/// RX3-b: a filter that fails with an ordinary error sends "Internal server error"; the filter declared before it,
/// which would have caught everything, does not run, because exactly one filter runs (P7).
#[tokio::test]
async fn rx3_b_failing_filter() {
    let log = Log::new();
    let events = log.clone();
    let breaking = filter(move |_: &Exception, _| {
        events.push("breaking");
        Err::<Reply, Exception>(io::Error::other("filter broke").into())
    });
    let route = message_pattern("p")
        .use_filters(log.filter::<Exception>("catch-all"))
        .use_filters(breaking);
    let route = fail_with(route, || BadRequestException::new("first"));
    let service = serve_routes(controller().route(route)).await;
    assert_eq!(service.ask(json!("p"), Json::Null).await, internal_error());
    assert_eq!(log.events(), ["breaking"]);
    service.stop().await.unwrap();
}

/// RX3: the error of a filter is sent to the caller by RX1 and RX2 as it is; it is not offered to the global
/// filters again, as `dispatch` returns it to the transport (see `p7_k_rpc_dispatch_returns_filter_error`).
#[tokio::test]
async fn rx3_c_error_of_a_filter_is_sent_as_it_is() {
    let log = Log::new();
    let own = filter(|_: &BadRequestException, _| {
        Err::<Reply, Exception>(RpcException::new("own").into())
    });
    let route = fail_with(message_pattern("p").use_filters(own), || {
        BadRequestException::new("first")
    });
    let globals = log.clone();
    let service = start_service(
        routes_setup(controller().route(route)),
        |server| server,
        |app| {
            app.use_global_filters(globals.filter::<Exception>("global"));
        },
    )
    .await;
    let answer = service.ask(json!("p"), Json::Null).await;
    assert_eq!(
        answer,
        failure(json!({ "status": "error", "message": "own" }))
    );
    assert_eq!(log.events(), [] as [&str; 0]);
    service.stop().await.unwrap();
}

/// RX4: a guard that returns `false` gives the caller `RpcException("Forbidden resource")`, as NestJS 12.7.4 does.
#[tokio::test]
async fn rx4_a_forbidden_resource() {
    let route = message_pattern("p").use_guards(guard(|_| Ok(false)));
    let service = serve_routes(controller().route(route.handler(Log::new().handler()))).await;
    let answer = service.ask(json!("p"), Json::Null).await;
    assert_eq!(
        answer,
        failure(json!({ "status": "error", "message": "Forbidden resource" }))
    );
    service.stop().await.unwrap();
}

/// RX4: the exception of a rejected guard is an `RpcException`, so a filter on that type catches it.
#[tokio::test]
async fn rx4_a_filter_on_rpc_exception_catches_a_rejection() {
    let log = Log::new();
    let events = log.clone();
    let route = message_pattern("p")
        .use_guards(guard(|_| Ok(false)))
        .use_filters(filter(move |exception: &RpcException, _| {
            events.push(format!("filter {exception}"));
            Ok(Reply::data("caught"))
        }));
    let service = serve_routes(controller().route(route.handler(Log::new().handler()))).await;
    assert_eq!(
        service.ask(json!("p"), Json::Null).await,
        response(json!("caught"))
    );
    assert_eq!(log.events(), ["filter Forbidden resource"]);
    service.stop().await.unwrap();
}

/// RX4: the same guard on an HTTP route still gives the 403 of P2-a.
#[tokio::test]
async fn rx4_b_guard_on_http_is_403() {
    let route = RouteBuilder::get("").use_guards(guard(|_| Ok(false)));
    let router = router(controller().route(route.handler(Log::new().handler()))).await;
    let body = json!({ "message": "Forbidden resource", "error": "Forbidden", "statusCode": 403 });
    assert_eq!(call("GET", "/x").send(&router).await.json(), (403, body));
}

/// Starts service B, whose handler fails with an `RpcException` carrying "from b".
async fn service_b() -> Service {
    serve_routes(controller().route(failing(|| RpcException::new("from b")))).await
}

/// RX7-a: a handler that calls another service and passes its failure on with `?` gives its caller "Internal server
/// error": the exception of the other service does not travel on by accident.
#[tokio::test]
async fn rx7_a_error_of_another_service_is_not_passed_on() {
    let b = service_b().await;
    let client = Arc::new(b.client());
    let route = message_pattern("p").handler(move |_: Arc<TestController>| {
        let client = client.clone();
        async move {
            let value: Json = client.send("p", Json::Null).await?;
            Ok::<_, Exception>(value)
        }
    });
    let a = serve_routes(controller().route(route)).await;
    assert_eq!(a.ask(json!("p"), Json::Null).await, internal_error());
    a.stop().await.unwrap();
    b.stop().await.unwrap();
}

/// RX7-b: a handler that returns the exception of `ClientError::Remote` gives its caller the error of the other
/// service.
#[tokio::test]
async fn rx7_b_error_of_another_service_is_passed_on_by_hand() {
    let b = service_b().await;
    let client = Arc::new(b.client());
    let route = message_pattern("p").handler(move |_: Arc<TestController>| {
        let client = client.clone();
        async move {
            match client.send::<Json>("p", Json::Null).await {
                Ok(value) => Ok(value),
                Err(ClientError::Remote(error)) => Err(Exception::from(error)),
                Err(other) => Err(Exception::from(other)),
            }
        }
    });
    let a = serve_routes(controller().route(route)).await;
    let answer = a.ask(json!("p"), Json::Null).await;
    assert_eq!(
        answer,
        failure(json!({ "status": "error", "message": "from b" }))
    );
    a.stop().await.unwrap();
    b.stop().await.unwrap();
}

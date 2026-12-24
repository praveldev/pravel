//! Exceptions, the default filter and the "extends" rule: rules E1 to E3.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/common/exceptions/*.ts` for statuses, descriptions and
//! `createBody`; `packages/core/exceptions/base-exception-filter.ts` for the default response.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{error::Error, fmt, io, sync::Arc};

use pravel::prelude::*;
use pravel_parity::*;
use serde_json::json;

/// Builds the route `GET /x`, which fails with the exception made by `make`, behind the given controller.
async fn failing<E, F>(controller: ControllerBuilder<TestController>, make: F) -> axum::Router
where
    E: Into<Exception> + Send + 'static,
    F: Fn() -> E + Send + Sync + 'static,
{
    let route = RouteBuilder::get("x").handler(move |_: Arc<TestController>| {
        let error = make();
        async move { Err::<(), E>(error) }
    });
    router(controller.route(route)).await
}

/// Starts a controller at the root.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("")
}

/// Returns the default response to an exception.
async fn answer<E, F>(make: F) -> (u16, Value)
where
    E: Into<Exception> + Send + 'static,
    F: Fn() -> E + Send + Sync + 'static,
{
    let router = failing(controller(), make).await;
    call("GET", "/x").send(&router).await.json()
}

/// Runs `$check!(Type, status, description)` for every built-in subclass.
macro_rules! for_every_subclass {
    ($check:ident) => {
        $check!(BadRequestException, 400, "Bad Request");
        $check!(UnauthorizedException, 401, "Unauthorized");
        $check!(ForbiddenException, 403, "Forbidden");
        $check!(NotFoundException, 404, "Not Found");
        $check!(MethodNotAllowedException, 405, "Method Not Allowed");
        $check!(NotAcceptableException, 406, "Not Acceptable");
        $check!(RequestTimeoutException, 408, "Request Timeout");
        $check!(ConflictException, 409, "Conflict");
        $check!(GoneException, 410, "Gone");
        $check!(PreconditionFailedException, 412, "Precondition Failed");
        $check!(PayloadTooLargeException, 413, "Payload Too Large");
        $check!(UnsupportedMediaTypeException, 415, "Unsupported Media Type");
        $check!(ImATeapotException, 418, "I'm a teapot");
        $check!(MisdirectedException, 421, "Misdirected");
        $check!(UnprocessableEntityException, 422, "Unprocessable Entity");
        $check!(InternalServerErrorException, 500, "Internal Server Error");
        $check!(NotImplementedException, 501, "Not Implemented");
        $check!(BadGatewayException, 502, "Bad Gateway");
        $check!(ServiceUnavailableException, 503, "Service Unavailable");
        $check!(GatewayTimeoutException, 504, "Gateway Timeout");
        $check!(
            HttpVersionNotSupportedException,
            505,
            "HTTP Version Not Supported"
        );
    };
}

/// E1: `X::new(message)` answers with message, description and status.
#[tokio::test]
async fn e1_a_message() {
    macro_rules! check {
        ($type:ident, $status:literal, $description:literal) => {
            let body = json!({ "message": "m", "error": $description, "statusCode": $status });
            assert_eq!(answer(|| $type::new("m")).await, ($status, body));
        };
    }
    for_every_subclass!(check);
}

/// E1: `X::default()` answers with the description as message.
#[tokio::test]
async fn e1_b_default() {
    macro_rules! check {
        ($type:ident, $status:literal, $description:literal) => {
            let body = json!({ "message": $description, "statusCode": $status });
            assert_eq!(answer($type::default).await, ($status, body));
        };
    }
    for_every_subclass!(check);
}

/// E1: a plain `HttpException` message is wrapped without an `error` field.
#[tokio::test]
async fn e1_c_plain_message() {
    let body = json!({ "statusCode": 418, "message": "m" });
    let result = answer(|| HttpException::new("m", StatusCode::IM_A_TEAPOT)).await;
    assert_eq!(result, (418, body));
}

/// E1: a complete JSON body is sent unchanged.
#[tokio::test]
async fn e1_d_json_body() {
    let body = json!({ "code": "E1", "details": [1, 2] });
    let copy = body.clone();
    let result = answer(move || HttpException::new(copy.clone(), StatusCode::CONFLICT)).await;
    assert_eq!(result, (409, body.clone()));
    let copy = body.clone();
    let result = answer(move || NotFoundException::from_body(copy.clone())).await;
    assert_eq!(result, (404, body));
}

/// E1: the cause of an exception never reaches the client.
#[tokio::test]
async fn e1_e_cause_is_hidden() {
    let make = || NotFoundException::new("m").with_cause(io::Error::other("secret"));
    let body = json!({ "message": "m", "error": "Not Found", "statusCode": 404 });
    assert_eq!(answer(make).await, (404, body));
}

/// E1: an empty message counts as no message.
/// NestJS: `HttpException.createBody` in `packages/common/exceptions/http.exception.ts`.
#[tokio::test]
async fn e1_f_empty_message() {
    macro_rules! check {
        ($type:ident, $status:literal, $description:literal) => {
            let default = json!({ "message": $description, "statusCode": $status });
            assert_eq!(answer(|| $type::new("")).await, ($status, default));
            let described = json!({ "message": "d", "statusCode": $status });
            let result = answer(|| $type::with_description("", "d")).await;
            assert_eq!(result, ($status, described));
        };
    }
    for_every_subclass!(check);
}

/// E1: a filter typed on a subclass can use the members inherited from `HttpException`.
/// NestJS: `getStatus` and `getResponse` in `packages/common/exceptions/http.exception.ts`.
#[tokio::test]
async fn e1_g_inherited_members() {
    let echo = filter(|exception: &NotFoundException, _| {
        let ExceptionBody::Json(response) = exception.get_response() else {
            return Ok(Reply::data("not JSON"));
        };
        let status = exception.get_status().as_u16();
        Ok(Reply::data(
            json!({ "status": status, "response": response }),
        ))
    });
    let route = RouteBuilder::get("")
        .use_filters(echo)
        .handler(|_: Arc<TestController>| async { Err::<(), _>(NotFoundException::new("x")) });
    let router = router(ControllerBuilder::new("x").route(route)).await;
    let response = json!({ "message": "x", "error": "Not Found", "statusCode": 404 });
    let expected = json!({ "status": 404, "response": response });
    assert_eq!(
        call("GET", "/x").send(&router).await.json(),
        (404, expected)
    );
}

/// E3: a filter on `HttpException` catches its subclasses.
#[tokio::test]
async fn e3_a_filter_on_parent() {
    let log = Log::new();
    let controller = controller().use_filters(log.filter::<HttpException>("parent"));
    let router = failing(controller, NotFoundException::default).await;
    let answer = call("GET", "/x").send(&router).await;
    assert_eq!(answer.plain(), (404, "parent"));
    assert_eq!(log.events(), ["parent"]);
}

/// E3: a filter on one subclass does not catch another one.
#[tokio::test]
async fn e3_b_filter_on_sibling() {
    let log = Log::new();
    let controller = controller().use_filters(log.filter::<NotFoundException>("sibling"));
    let router = failing(controller, ConflictException::default).await;
    let body = json!({ "message": "Conflict", "statusCode": 409 });
    assert_eq!(call("GET", "/x").send(&router).await.json(), (409, body));
    assert_eq!(log.take().len(), 0);
}

/// User exception, written `class CatNotFound extends NotFoundException` in NestJS.
#[derive(Debug)]
struct CatNotFound(NotFoundException);

impl fmt::Display for CatNotFound {
    /// Writes the parent's message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for CatNotFound {
    /// Returns the exception this type extends.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.0)
    }
}

/// Creates a user exception.
fn cat_not_found() -> CatNotFound {
    CatNotFound(NotFoundException::new("no cat"))
}

/// E3: a user type that extends `NotFoundException` is a 404 and matches filters on each of its ancestors.
#[tokio::test]
async fn e3_c_user_type() {
    let body = json!({ "message": "no cat", "error": "Not Found", "statusCode": 404 });
    assert_eq!(answer(cat_not_found).await, (404, body));

    let log = Log::new();
    let own = controller().use_filters(log.filter::<CatNotFound>("own"));
    let parent = controller().use_filters(log.filter::<NotFoundException>("parent"));
    let root = controller().use_filters(log.filter::<HttpException>("root"));
    for controller in [own, parent, root] {
        let router = failing(controller, cat_not_found).await;
        assert_eq!(call("GET", "/x").send(&router).await.status, 404);
    }
    assert_eq!(log.events(), ["own", "parent", "root"]);
}

/// E3: a cause does not make the exception match a filter on the cause's type.
#[tokio::test]
async fn e3_d_cause_does_not_match() {
    let log = Log::new();
    let controller = controller().use_filters(log.filter::<io::Error>("cause"));
    let make = || NotFoundException::new("m").with_cause(io::Error::other("secret"));
    let router = failing(controller, make).await;
    assert_eq!(call("GET", "/x").send(&router).await.status, 404);
    assert_eq!(log.take().len(), 0);
}

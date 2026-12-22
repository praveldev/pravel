//! HTTP middleware, the part that does not depend on modules or routing.

use std::{future::Future, sync::Arc};

use crate::{ArgumentsHost, BoxFuture, HttpResponse, Result};

/// HTTP middleware (`NestMiddleware`). Runs before the guards of the routes it is bound to. A struct with
/// `#[injectable]` can be middleware and get its dependencies from the module that binds it.
///
/// The method is `handle`, not `use`, because `use` is a Rust keyword.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not middleware",
    note = "implement `Middleware` for `{Self}`; a guard belongs in `use_guards`"
)]
pub trait Middleware: Send + Sync + 'static {
    /// Handles a request (`use(req, res, next)`). Call `next.run().await` to continue and get the response; return
    /// a response without calling it to answer early. An error goes to the global exception filters.
    fn handle(
        &self,
        host: &ArgumentsHost,
        next: Next<'_>,
    ) -> impl Future<Output = Result<HttpResponse>> + Send;
}

impl<M: Middleware> Middleware for Arc<M> {
    /// Delegates to the shared middleware.
    fn handle(
        &self,
        host: &ArgumentsHost,
        next: Next<'_>,
    ) -> impl Future<Output = Result<HttpResponse>> + Send {
        (**self).handle(host, next)
    }
}

/// The rest of the chain after a middleware: later middleware, then guards, interceptors, pipes, handler and
/// filters (`next` of `NestMiddleware`).
pub struct Next<'a> {
    rest: BoxFuture<'a, HttpResponse>,
}

impl<'a> Next<'a> {
    /// Wraps the rest of the chain. Called by the framework and by middleware unit tests; the future must not
    /// start work before it is polled.
    pub fn new(rest: BoxFuture<'a, HttpResponse>) -> Self {
        Self { rest }
    }

    /// Runs the rest of the chain and returns its response. Never fails: errors after the middleware have already
    /// been turned into a response by the filters.
    pub async fn run(self) -> HttpResponse {
        self.rest.await
    }
}

#[cfg(test)]
mod tests {
    use http::{HeaderValue, Method, Uri};

    use super::*;
    use crate::{Body, ForbiddenException, HttpRequest, test_util::run};

    /// Builds a host for a `GET /` request.
    fn host() -> ArgumentsHost {
        ArgumentsHost::http(HttpRequest::new(
            Method::GET,
            Uri::from_static("/"),
            http::HeaderMap::new(),
            Vec::new(),
            Body::empty(),
            1024,
        ))
    }

    /// Builds the rest of a chain that answers with the status `status`.
    fn rest(status: u16) -> Next<'static> {
        Next::new(Box::pin(async move {
            let mut response = HttpResponse::new(Body::empty());
            *response.status_mut() = http::StatusCode::from_u16(status).unwrap();
            response
        }))
    }

    /// Adds a header to the response of the rest of the chain.
    struct Stamp;

    impl Middleware for Stamp {
        /// Runs the chain, then stamps the response.
        async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
            let mut response = next.run().await;
            response
                .headers_mut()
                .insert("x-stamp", HeaderValue::from_static("1"));
            Ok(response)
        }
    }

    /// Answers without calling the rest of the chain, or fails.
    struct Stop(bool);

    impl Middleware for Stop {
        /// Returns a 401 response, or a 403 error when asked to fail.
        async fn handle(&self, _host: &ArgumentsHost, _next: Next<'_>) -> Result<HttpResponse> {
            if self.0 {
                return Err(ForbiddenException::new("no").into());
            }
            let mut response = HttpResponse::new(Body::empty());
            *response.status_mut() = http::StatusCode::UNAUTHORIZED;
            Ok(response)
        }
    }

    /// A middleware sees the response of the chain, directly and through an `Arc`.
    #[test]
    fn next_returns_the_response_of_the_chain() {
        let direct = run(Stamp.handle(&host(), rest(404))).unwrap();
        assert_eq!(direct.status(), 404);
        assert_eq!(direct.headers()["x-stamp"], "1");
        let shared = run(Arc::new(Stamp).handle(&host(), rest(201))).unwrap();
        assert_eq!(shared.status(), 201);
        assert_eq!(shared.headers()["x-stamp"], "1");
    }

    /// A middleware that does not call `next` answers early, and its error is returned as it is.
    #[test]
    fn answering_early_skips_the_chain() {
        let answered = run(Stop(false).handle(&host(), rest(200))).unwrap();
        assert_eq!(answered.status(), 401);
        let failed = run(Stop(true).handle(&host(), rest(200)));
        assert_eq!(failed.unwrap_err().as_http().unwrap().get_status(), 403);
    }
}

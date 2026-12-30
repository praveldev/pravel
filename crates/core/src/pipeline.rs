//! The compiled chain of one route and the type erasure behind it.

use std::sync::Arc;

use pravel_common::{
    ArgumentMetadata, ArgumentsHost, BODY_LIMIT, BoxFuture, CallHandler, CanActivate, Catch,
    ClassInfo, ContextType, Exception, ExceptionFilter, ExecutionContext, ForbiddenException,
    HandlerInfo, HttpResponse, Interceptor, Next as MiddlewareNext, NextHandler, PipeTransform,
    Reply, Result, RpcException, StatusCode, Value, default_exception_reply,
};

use crate::{Reflector, middleware::Slot};

/// Guard behind a trait object.
pub(crate) trait ErasedGuard: Send + Sync {
    /// Calls the guard through a boxed future.
    fn call<'a>(&'a self, ctx: &'a ExecutionContext) -> BoxFuture<'a, Result<bool>>;
}

impl<G: CanActivate> ErasedGuard for G {
    /// Boxes the guard's future.
    fn call<'a>(&'a self, ctx: &'a ExecutionContext) -> BoxFuture<'a, Result<bool>> {
        Box::pin(self.can_activate(ctx))
    }
}

/// Interceptor behind a trait object.
pub(crate) trait ErasedInterceptor: Send + Sync {
    /// Runs the interceptor around `next`.
    fn call<'a>(&'a self, next: Next<'a>) -> BoxFuture<'a, Result<Reply>>;
}

impl<I: Interceptor> ErasedInterceptor for I {
    /// Boxes the interceptor's future, which also holds `next`.
    fn call<'a>(&'a self, next: Next<'a>) -> BoxFuture<'a, Result<Reply>> {
        Box::pin(async move { self.intercept(next.ctx, CallHandler::new(&next)).await })
    }
}

/// Route-level pipe behind a trait object.
pub(crate) trait ErasedPipe: Send + Sync {
    /// Runs the pipe on one argument.
    fn call<'a>(
        &'a self,
        value: Value,
        metadata: &'a ArgumentMetadata,
    ) -> BoxFuture<'a, Result<Value>>;
}

impl<P: PipeTransform<Value, Output = Value>> ErasedPipe for P {
    /// Boxes the pipe's future.
    fn call<'a>(
        &'a self,
        value: Value,
        metadata: &'a ArgumentMetadata,
    ) -> BoxFuture<'a, Result<Value>> {
        Box::pin(self.transform(value, metadata))
    }
}

/// Exception filter behind a trait object.
pub(crate) trait ErasedFilter: Send + Sync {
    /// Starts the filter, or returns `None` when it does not handle this exception.
    fn call<'a>(
        &'a self,
        exception: &'a Exception,
        host: &'a ArgumentsHost,
    ) -> Option<BoxFuture<'a, Result<Reply>>>;
}

impl<F: ExceptionFilter> ErasedFilter for F {
    /// Requires both `matches` and a successful view of the exception as the filter's type.
    fn call<'a>(
        &'a self,
        exception: &'a Exception,
        host: &'a ArgumentsHost,
    ) -> Option<BoxFuture<'a, Result<Reply>>> {
        if !self.matches(exception) {
            return None;
        }
        let selected = F::Exception::select(exception)?;
        Some(Box::pin(self.catch(selected, host)))
    }
}

/// Argument resolution and handler behind a trait object.
pub(crate) trait ErasedEndpoint: Send + Sync {
    /// Resolves the arguments and calls the handler.
    fn call<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        pipes: RoutePipes<'a>,
    ) -> BoxFuture<'a, Result<Reply>>;
}

/// Enhancers declared at one level, in declaration order.
#[derive(Default)]
pub(crate) struct Enhancers {
    pub(crate) guards: Vec<Arc<dyn ErasedGuard>>,
    pub(crate) interceptors: Vec<Arc<dyn ErasedInterceptor>>,
    pub(crate) pipes: Vec<Arc<dyn ErasedPipe>>,
    pub(crate) filters: Vec<Arc<dyn ErasedFilter>>,
}

impl Enhancers {
    /// Appends a guard.
    pub(crate) fn add_guard<G: CanActivate>(&mut self, guard: G) {
        #[cfg(feature = "__testing")]
        if let Some(replacement) = crate::overrides::guard::<G>() {
            self.guards.push(replacement);
            return;
        }
        self.guards.push(Arc::new(guard));
    }

    /// Appends an interceptor.
    pub(crate) fn add_interceptor<I: Interceptor>(&mut self, interceptor: I) {
        #[cfg(feature = "__testing")]
        if let Some(replacement) = crate::overrides::interceptor::<I>() {
            self.interceptors.push(replacement);
            return;
        }
        self.interceptors.push(Arc::new(interceptor));
    }

    /// Appends a route-level pipe.
    pub(crate) fn add_pipe<P: PipeTransform<Value, Output = Value>>(&mut self, pipe: P) {
        #[cfg(feature = "__testing")]
        if let Some(replacement) = crate::overrides::pipe::<P>() {
            self.pipes.push(replacement);
            return;
        }
        self.pipes.push(Arc::new(pipe));
    }

    /// Appends an exception filter.
    pub(crate) fn add_filter<F: ExceptionFilter>(&mut self, filter: F) {
        #[cfg(feature = "__testing")]
        if let Some(replacement) = crate::overrides::filter::<F>() {
            self.filters.push(replacement);
            return;
        }
        self.filters.push(Arc::new(filter));
    }

    /// Adds the enhancers of `other` after the ones already here, kind by kind.
    pub(crate) fn append(&mut self, other: Self) {
        self.guards.extend(other.guards);
        self.interceptors.extend(other.interceptors);
        self.pipes.extend(other.pipes);
        self.filters.extend(other.filters);
    }

    /// Concatenates levels, given from global to method.
    pub(crate) fn merge(levels: &[&Self]) -> Self {
        let mut merged = Self::default();
        for level in levels {
            merged.guards.extend_from_slice(&level.guards);
            merged.interceptors.extend_from_slice(&level.interceptors);
            merged.pipes.extend_from_slice(&level.pipes);
            merged.filters.extend_from_slice(&level.filters);
        }
        merged
    }

    /// Returns the filters in the order they are tried: the exact reverse of their declaration.
    pub(crate) fn filters_to_try(&self) -> Box<[Arc<dyn ErasedFilter>]> {
        self.filters.iter().rev().cloned().collect()
    }
}

/// Route-level pipes (global, controller, method), already ordered.
#[derive(Clone, Copy)]
pub struct RoutePipes<'a> {
    pub(crate) pipes: &'a [Arc<dyn ErasedPipe>],
}

impl RoutePipes<'_> {
    /// Tells whether the route has no pipe of its own.
    pub(crate) fn is_empty(&self) -> bool {
        self.pipes.is_empty()
    }

    /// Runs the route-level pipes in order. Fails with the first pipe error.
    pub async fn apply(&self, mut value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
        for pipe in self.pipes {
            value = pipe.call(value, metadata).await?;
        }
        Ok(value)
    }
}

/// Position in the interceptor chain. Lives on the caller's future; not allocated.
#[derive(Clone, Copy)]
pub(crate) struct Next<'a> {
    pipeline: &'a Pipeline,
    ctx: &'a ExecutionContext,
    index: usize,
}

impl<'a> Next<'a> {
    /// Runs the interceptor at `index`, or the endpoint when none is left.
    fn run(self) -> BoxFuture<'a, Result<Reply>> {
        let pipeline = self.pipeline;
        match pipeline.interceptors.get(self.index) {
            Some(interceptor) => interceptor.call(Next {
                index: self.index + 1,
                ..self
            }),
            None => {
                let pipes = RoutePipes {
                    pipes: &pipeline.pipes,
                };
                pipeline.endpoint.call(self.ctx, pipes)
            }
        }
    }
}

impl NextHandler for Next<'_> {
    /// Runs the rest of the chain from this position.
    fn call(&self) -> BoxFuture<'_, Result<Reply>> {
        self.run()
    }
}

/// Releases the request-scoped values of a host when the pipeline is done, or when its future is dropped, because a
/// value that holds a clone of the context would otherwise keep the host alive for ever.
pub(crate) struct Release<'a>(pub(crate) &'a ArgumentsHost);

impl Drop for Release<'_> {
    /// Drops the values of the host and refuses new ones.
    fn drop(&mut self) {
        self.0.release_scoped();
    }
}

/// One route's complete chain, built once during `init`.
#[derive(Clone)]
pub struct Pipeline {
    /// Middleware of the route, in the order it runs. Empty for a route nothing is bound to.
    middleware: Box<[Slot]>,
    guards: Box<[Arc<dyn ErasedGuard>]>,
    interceptors: Box<[Arc<dyn ErasedInterceptor>]>,
    pipes: Box<[Arc<dyn ErasedPipe>]>,
    /// Reversed: method, controller, global.
    filters: Box<[Arc<dyn ErasedFilter>]>,
    /// Reversed: the global filters only, for errors raised outside the route.
    global_filters: Box<[Arc<dyn ErasedFilter>]>,
    endpoint: Arc<dyn ErasedEndpoint>,
    handler: Arc<HandlerInfo>,
    class: Arc<ClassInfo>,
    default_status: StatusCode,
    /// `BODY_LIMIT` of the handler, else of its controller.
    body_limit: Option<usize>,
}

impl Pipeline {
    /// Builds a chain from its enhancers, given from global to method, and what it runs.
    pub(crate) fn new(
        levels: &[&Enhancers],
        endpoint: Arc<dyn ErasedEndpoint>,
        handler: Arc<HandlerInfo>,
        class: Arc<ClassInfo>,
        default_status: StatusCode,
    ) -> Self {
        let enhancers = Enhancers::merge(levels);
        let global_filters = levels
            .first()
            .map_or_else(Default::default, |global| global.filters_to_try());
        let body_limit = Reflector
            .get_all_and_override(&BODY_LIMIT, &[&*handler, &*class])
            .copied();
        Self {
            middleware: Box::new([]),
            global_filters,
            filters: enhancers.filters_to_try(),
            guards: enhancers.guards.into(),
            interceptors: enhancers.interceptors.into(),
            pipes: enhancers.pipes.into(),
            endpoint,
            handler,
            class,
            default_status,
            body_limit,
        }
    }

    /// Returns a copy of the chain that runs `middleware` first.
    pub(crate) fn with_middleware(&self, middleware: Vec<Slot>) -> Self {
        Self {
            middleware: middleware.into(),
            ..self.clone()
        }
    }

    /// Returns the handler description.
    pub fn handler(&self) -> &HandlerInfo {
        &self.handler
    }

    /// Runs the chain for any transport. Returns the exception when no custom filter handled it.
    pub async fn dispatch(&self, host: ArgumentsHost) -> Result<Reply> {
        let ctx = self.context(host);
        let _release = Release(&ctx);
        match self.run(&ctx).await {
            Ok(reply) => Ok(reply),
            Err(exception) => match run_filters(&self.filters, exception, &ctx).await {
                FilterOutcome::Handled(reply) => Ok(reply),
                FilterOutcome::Unmatched(exception) | FilterOutcome::Failed(exception) => {
                    Err(exception)
                }
            },
        }
    }

    /// Runs the chain and always produces an HTTP response, applying the default filter when needed. The middleware
    /// of the route runs first; an error it returns goes to the global filters only. A route with `BODY_LIMIT` sets
    /// the body limit of the request before that.
    pub async fn dispatch_http(&self, host: ArgumentsHost) -> HttpResponse {
        if let Some(limit) = self.body_limit
            && let Ok(http) = host.switch_to_http()
        {
            http.get_request().set_body_limit(limit);
        }
        if self.middleware.is_empty() {
            let ctx = self.context(host);
            let _release = Release(&ctx);
            return self.respond(&ctx).await;
        }
        let _release = Release(&host);
        self.through_middleware(0, &host).await
    }

    /// Runs the middleware from `index` on, then the rest of the chain.
    fn through_middleware<'a>(
        &'a self,
        index: usize,
        host: &'a ArgumentsHost,
    ) -> BoxFuture<'a, HttpResponse> {
        Box::pin(async move {
            // Skips the middleware whose binding does not cover this request.
            let mut slots = self.middleware.iter().enumerate().skip(index);
            let slot =
                slots.find(|(_, slot)| slot.when.as_ref().is_none_or(|when| when.applies(host)));
            let Some((index, slot)) = slot else {
                return self.respond(&self.context(host.clone())).await;
            };
            let next = MiddlewareNext::new(self.through_middleware(index + 1, host));
            match slot.middleware.call(host, next).await {
                Ok(response) => response,
                Err(exception) => {
                    let filters = &self.global_filters;
                    exception_response(filters, filters, exception, host).await
                }
            }
        })
    }

    /// Runs guards, interceptors, pipes and handler, and turns the result into a response.
    async fn respond(&self, ctx: &ExecutionContext) -> HttpResponse {
        let result = self.run(ctx).await;
        let mut response = match result.and_then(|reply| reply.into_http(self.default_status)) {
            Ok(response) => response,
            Err(exception) => {
                exception_response(&self.filters, &self.global_filters, exception, ctx).await
            }
        };
        // Headers that guards set, also on a 401, 403 or 500; those of the reply win.
        ctx.apply_response_headers(response.headers_mut());
        response
    }

    /// Answers a request the platform could not decode, through the global filters only, as NestJS does.
    /// Guards, interceptors and the handler do not run.
    pub async fn reject_http(
        &self,
        host: ArgumentsHost,
        exception: impl Into<Exception> + Send,
    ) -> HttpResponse {
        let _release = Release(&host);
        exception_response(
            &self.global_filters,
            &self.global_filters,
            exception.into(),
            &host,
        )
        .await
    }

    /// Adds the route description to a host.
    fn context(&self, host: ArgumentsHost) -> ExecutionContext {
        ExecutionContext::new(host, self.handler.clone(), self.class.clone())
    }

    /// Runs guards, interceptors, pipes and handler. Fails with the first error none of them handled.
    async fn run(&self, ctx: &ExecutionContext) -> Result<Reply> {
        for guard in &self.guards {
            if !guard.call(ctx).await? {
                return Err(forbidden(ctx));
            }
        }
        let first = Next {
            pipeline: self,
            ctx,
            index: 0,
        };
        first.run().await
    }
}

/// How a transport of another kind reports a refused guard, such as `WsException` for WebSockets. The transport stores
/// it with `ArgumentsHost::set_extension` before the pipeline runs. Without it, a refusal is a `ForbiddenException`.
#[derive(Clone, Copy)]
pub struct GuardRejection(
    /// Creates the error from the message "Forbidden resource".
    pub fn(&'static str) -> Exception,
);

/// Creates the error for a rejected guard: an `RpcException` in an RPC context (rule RX4), what the transport asks
/// for through [`GuardRejection`], else a `ForbiddenException`. All say "Forbidden resource", as in NestJS.
fn forbidden(ctx: &ExecutionContext) -> Exception {
    const MESSAGE: &str = "Forbidden resource";
    if ctx.get_type() == ContextType::Rpc {
        return RpcException::new(MESSAGE).into();
    }
    match ctx.extension::<GuardRejection>() {
        Some(GuardRejection(reject)) => reject(MESSAGE),
        None => ForbiddenException::new(MESSAGE).into(),
    }
}

/// What `run_filters` found.
enum FilterOutcome {
    /// A filter matched and produced a reply.
    Handled(Reply),
    /// No filter matched: the original exception.
    Unmatched(Exception),
    /// The matching filter failed: its own error.
    Failed(Exception),
}

/// Runs the first matching filter, telling apart "no filter matched" from "the filter failed".
async fn run_filters(
    filters: &[Arc<dyn ErasedFilter>],
    exception: Exception,
    host: &ArgumentsHost,
) -> FilterOutcome {
    for filter in filters {
        if let Some(caught) = filter.call(&exception, host) {
            return match caught.await {
                Ok(reply) => FilterOutcome::Handled(match reply.status() {
                    Some(_) => reply,
                    None => reply.with_status(exception_status(&exception)),
                }),
                Err(error) => FilterOutcome::Failed(error),
            };
        }
    }
    FilterOutcome::Unmatched(exception)
}

/// Returns the exception's HTTP status, or 500 when it is not an HTTP exception.
fn exception_status(exception: &Exception) -> StatusCode {
    exception
        .as_http()
        .map_or(StatusCode::INTERNAL_SERVER_ERROR, |http| http.get_status())
}

/// Turns an exception into a response: one custom filter at most, then the default filter.
///
/// When the matching filter fails, its error goes once through `global_filters`, then to the default filter.
pub(crate) async fn exception_response(
    filters: &[Arc<dyn ErasedFilter>],
    global_filters: &[Arc<dyn ErasedFilter>],
    exception: Exception,
    host: &ArgumentsHost,
) -> HttpResponse {
    let fallback = StatusCode::INTERNAL_SERVER_ERROR;
    let result = match run_filters(filters, exception, host).await {
        FilterOutcome::Handled(reply) => Ok(reply),
        FilterOutcome::Unmatched(exception) => Err(exception),
        FilterOutcome::Failed(error) => match run_filters(global_filters, error, host).await {
            FilterOutcome::Handled(reply) => Ok(reply),
            FilterOutcome::Unmatched(exception) | FilterOutcome::Failed(exception) => {
                Err(exception)
            }
        },
    };
    result
        .and_then(|reply| reply.into_http(fallback))
        .or_else(|exception| default_exception_reply(&exception).into_http(fallback))
        .unwrap_or_else(|_| {
            // Only reachable if a JSON tree failed to serialize.
            let mut response = HttpResponse::default();
            *response.status_mut() = fallback;
            response
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pravel_common::{
        Metadata, NotFoundException, ParseIntPipe, RpcMessage, UnauthorizedException,
    };
    use serde_json::json;

    use super::*;
    use crate::{ParamSource, custom, custom_typed};
    use pravel_common::{Middleware, Next};

    /// Shared list of events.
    type Log = Arc<Mutex<Vec<String>>>;

    /// Enhancer of every kind that records its name.
    #[derive(Clone)]
    struct Probe {
        name: &'static str,
        log: Log,
    }

    impl Probe {
        /// Records an event.
        fn record(&self, event: &str) {
            let mut log = self.log.lock().unwrap();
            log.push(format!("{event} {}", self.name));
        }
    }

    impl CanActivate for Probe {
        /// Records and allows.
        async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
            self.record("guard");
            Ok(true)
        }
    }

    impl Interceptor for Probe {
        /// Records before and after the inner steps.
        async fn intercept(&self, _ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
            self.record("before");
            let result = next.handle().await;
            self.record("after");
            result
        }
    }

    impl PipeTransform for Probe {
        type Output = Value;

        /// Records and returns the value.
        async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<Value> {
            self.record("pipe");
            Ok(value)
        }
    }

    impl ExceptionFilter for Probe {
        type Exception = NotFoundException;

        /// Records and answers without a status.
        async fn catch(&self, _: &NotFoundException, _host: &ArgumentsHost) -> Result<Reply> {
            self.record("filter");
            Ok(Reply::data("caught"))
        }
    }

    /// Filter that catches everything and always fails.
    struct Failing;

    impl ExceptionFilter for Failing {
        type Exception = Exception;

        /// Fails with a different exception.
        async fn catch(&self, _: &Exception, _host: &ArgumentsHost) -> Result<Reply> {
            Err(UnauthorizedException::new("filter failed").into())
        }
    }

    /// Endpoint that applies the route pipes once, then succeeds or fails.
    struct End {
        log: Log,
        found: bool,
    }

    impl ErasedEndpoint for End {
        /// Records the handler call.
        fn call<'a>(
            &'a self,
            _ctx: &'a ExecutionContext,
            pipes: RoutePipes<'a>,
        ) -> BoxFuture<'a, Result<Reply>> {
            Box::pin(async move {
                let metadata = ArgumentMetadata::new(pravel_common::ParamType::Param, None);
                let value = pipes.apply(json!(1), &metadata).await?;
                self.log.lock().unwrap().push("handler".to_owned());
                if self.found {
                    Ok(Reply::data(value))
                } else {
                    Err(NotFoundException::new("nothing").into())
                }
            })
        }
    }

    /// Enhancers of one level, each a probe with the level's name.
    fn level(name: &'static str, log: &Log) -> Enhancers {
        let probe = Probe {
            name,
            log: log.clone(),
        };
        Enhancers {
            guards: vec![Arc::new(probe.clone())],
            interceptors: vec![Arc::new(probe.clone())],
            pipes: vec![Arc::new(probe.clone())],
            filters: vec![Arc::new(probe)],
        }
    }

    /// Builds a pipeline over three probe levels and dispatches one message.
    async fn dispatch(found: bool, extra: Enhancers) -> (Result<Reply>, String) {
        let log = Log::default();
        let levels = [level("g", &log), level("c", &log), level("m", &log), extra];
        let pipeline = Pipeline::new(
            &levels.each_ref(),
            Arc::new(End {
                log: log.clone(),
                found,
            }),
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
            StatusCode::OK,
        );
        let host = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
        let result = pipeline.dispatch(host).await;
        let events = log.lock().unwrap().join(", ");
        (result, events)
    }

    /// Events of a run up to and including the interceptors' "after" parts.
    const FULL_RUN: &str = "guard g, guard c, guard m, before g, before c, before m, \
        pipe g, pipe c, pipe m, handler, after m, after c, after g";

    /// The three levels run in the documented order.
    #[tokio::test]
    async fn order_of_a_successful_run() {
        let (result, events) = dispatch(true, Enhancers::default()).await;
        assert_eq!(result.unwrap().into_value().unwrap(), json!(1));
        assert_eq!(events, FULL_RUN);
    }

    /// An error passes the interceptors, then reaches the nearest filter only, which inherits its status.
    #[tokio::test]
    async fn nearest_filter_catches() {
        let (result, events) = dispatch(false, Enhancers::default()).await;
        assert_eq!(result.unwrap().status(), Some(StatusCode::NOT_FOUND));
        assert_eq!(events, format!("{FULL_RUN}, filter m"));
    }

    /// A failing filter hands its own error to the default filter, not to another filter.
    #[tokio::test]
    async fn failing_filter_is_final() {
        let extra = Enhancers {
            filters: vec![Arc::new(Failing)],
            ..Enhancers::default()
        };
        let (result, events) = dispatch(false, extra).await;
        assert_eq!(result.unwrap_err().to_string(), "filter failed");
        assert_eq!(events, FULL_RUN);
    }

    /// Guard that rejects.
    struct Deny;

    impl CanActivate for Deny {
        /// Rejects every call.
        async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
            Ok(false)
        }
    }

    /// Runs a pipeline with a rejecting guard on `host` and returns its error.
    async fn rejected(host: ArgumentsHost) -> Exception {
        let levels = [Enhancers {
            guards: vec![Arc::new(Deny)],
            ..Enhancers::default()
        }];
        let end = End {
            log: Log::default(),
            found: true,
        };
        let pipeline = Pipeline::new(
            &levels.each_ref(),
            Arc::new(end),
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
            StatusCode::OK,
        );
        pipeline.dispatch(host).await.unwrap_err()
    }

    /// RX4: a rejected guard gives an `RpcException` in an RPC context, and is not an HTTP exception there.
    #[tokio::test]
    async fn rx4_rejected_guard_in_an_rpc_context() {
        let exception = rejected(ArgumentsHost::rpc(RpcMessage::new("p", Value::Null))).await;
        let rpc = exception.downcast_ref::<RpcException>().unwrap();
        assert_eq!(rpc.get_error(), &"Forbidden resource".into());
        assert!(exception.as_http().is_none());
    }

    /// RX4: every other context keeps the `ForbiddenException`.
    #[tokio::test]
    async fn rx4_rejected_guard_in_another_context() {
        let exception = rejected(ArgumentsHost::custom("ws", ())).await;
        assert_eq!(exception.as_http().unwrap().get_status(), 403);
        assert!(exception.downcast_ref::<RpcException>().is_none());
    }

    /// A transport that stores a `GuardRejection` chooses the error of a rejected guard.
    #[tokio::test]
    async fn a_transport_chooses_the_error_of_a_rejected_guard() {
        let host = ArgumentsHost::custom("ws", ());
        host.set_extension(GuardRejection(|message| RpcException::new(message).into()));
        let exception = rejected(host).await;
        let rpc = exception.downcast_ref::<RpcException>().unwrap();
        assert_eq!(rpc.get_error(), &"Forbidden resource".into());
    }

    /// Guard that sets two response headers and then allows or refuses.
    struct Stamp {
        allow: bool,
    }

    impl CanActivate for Stamp {
        /// Sets `x-guard` and `x-own`, and answers as configured.
        async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
            ctx.set_response_header(
                http::HeaderName::from_static("x-guard"),
                http::HeaderValue::from_static("set"),
            );
            ctx.set_response_header(
                http::HeaderName::from_static("x-own"),
                http::HeaderValue::from_static("guard"),
            );
            Ok(self.allow)
        }
    }

    /// Endpoint that answers with its own `x-own` header.
    struct Own;

    impl ErasedEndpoint for Own {
        /// Answers with a header that the guard also set.
        fn call<'a>(
            &'a self,
            _ctx: &'a ExecutionContext,
            _pipes: RoutePipes<'a>,
        ) -> BoxFuture<'a, Result<Reply>> {
            Box::pin(async {
                Ok(Reply::data(1).with_header(
                    http::HeaderName::from_static("x-own"),
                    http::HeaderValue::from_static("handler"),
                ))
            })
        }
    }

    /// Returns an empty `GET /`.
    fn get() -> pravel_common::HttpRequest {
        pravel_common::HttpRequest::new(
            http::Method::GET,
            http::Uri::from_static("/"),
            http::HeaderMap::new(),
            Vec::new(),
            pravel_common::Body::empty(),
            1024,
        )
    }

    /// Builds a pipeline with a `Stamp` guard.
    fn stamping(allow: bool) -> Pipeline {
        let levels = [Enhancers {
            guards: vec![Arc::new(Stamp { allow })],
            ..Enhancers::default()
        }];
        Pipeline::new(
            &levels.each_ref(),
            Arc::new(Own),
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
            StatusCode::OK,
        )
    }

    /// Runs an HTTP request through a pipeline with a `Stamp` guard.
    async fn stamped(allow: bool) -> HttpResponse {
        stamping(allow)
            .dispatch_http(ArgumentsHost::http(get()))
            .await
    }

    /// Runs a request through a `Stamp` pipeline with an `Observe` middleware in front.
    async fn observed(early: bool) -> HttpResponse {
        let slot = Slot {
            middleware: Arc::new(Observe { early }),
            when: None,
        };
        stamping(true)
            .with_middleware(vec![slot])
            .dispatch_http(ArgumentsHost::http(get()))
            .await
    }

    /// RH-R1, RH-R2: headers set by a guard are on the answer of the handler and on a refusal; the handler's wins.
    #[tokio::test]
    async fn rh_guard_headers_reach_every_answer() {
        let allowed = stamped(true).await;
        assert_eq!(allowed.status(), StatusCode::OK);
        assert_eq!(allowed.headers()["x-guard"], "set");
        assert_eq!(allowed.headers()["x-own"], "handler");
        let refused = stamped(false).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(refused.headers()["x-guard"], "set");
        assert_eq!(refused.headers()["x-own"], "guard");
    }

    /// Middleware that marks the answer of the rest with what it saw of `x-guard`, or answers early.
    struct Observe {
        early: bool,
    }

    impl Middleware for Observe {
        /// Copies `x-guard` of the inner response into `x-seen`, or sets a header and answers without `next`.
        async fn handle(&self, host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
            if self.early {
                host.set_response_header(
                    http::HeaderName::from_static("x-guard"),
                    http::HeaderValue::from_static("middleware"),
                );
                return Ok(HttpResponse::new(pravel_common::Body::empty()));
            }
            let mut response = next.run().await;
            if let Some(value) = response.headers().get("x-guard").cloned() {
                response.headers_mut().insert("x-seen", value);
            }
            Ok(response)
        }
    }

    /// RH-R1: module middleware sees the headers on the response of `next`.
    #[tokio::test]
    async fn rh_middleware_sees_guard_headers() {
        let response = observed(false).await;
        assert_eq!(response.headers()["x-seen"], "set");
    }

    /// RH-R3: an early answer of middleware and a rejected request have none of the headers.
    #[tokio::test]
    async fn rh_answers_without_guards_have_no_headers() {
        let early = observed(true).await;
        assert!(!early.headers().contains_key("x-guard"));
        let host = ArgumentsHost::http(get());
        let rejected = stamping(true)
            .reject_http(host, Exception::from(NotFoundException::new("no")))
            .await;
        assert!(!rejected.headers().contains_key("x-guard"));
    }

    /// RX5: a filter for `HttpException` does not catch an `RpcException`; one for `RpcException` does.
    #[tokio::test]
    async fn rx5_rpc_exception_matches_its_own_type() {
        /// Filter for the exception type `E` that answers with a marker.
        struct Marker<E>(std::marker::PhantomData<fn() -> E>);

        impl<E: std::error::Error + Send + Sync + 'static> ExceptionFilter for Marker<E> {
            type Exception = E;

            /// Answers with a marker body.
            async fn catch(&self, _: &E, _host: &ArgumentsHost) -> Result<Reply> {
                Ok(Reply::data("caught"))
            }
        }

        let host = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
        let exception: Exception = RpcException::new("x").into();
        let http = Marker::<pravel_common::HttpException>(std::marker::PhantomData);
        let rpc = Marker::<RpcException>(std::marker::PhantomData);
        assert!(ErasedFilter::call(&http, &exception, &host).is_none());
        let caught = ErasedFilter::call(&rpc, &exception, &host).unwrap();
        assert!(caught.await.is_ok());
    }

    /// Global filter that catches only `UnauthorizedException`, answering without a status.
    struct CatchUnauthorized;

    impl ExceptionFilter for CatchUnauthorized {
        type Exception = UnauthorizedException;

        /// Answers with a marker body.
        async fn catch(&self, _: &UnauthorizedException, _host: &ArgumentsHost) -> Result<Reply> {
            Ok(Reply::data("global"))
        }
    }

    /// Runs `exception_response` for a route-level and a global filter list. Returns the status and the kind of
    /// body: `text` for the marker reply of `CatchUnauthorized`, `json` for the default filter.
    async fn respond(
        route: Vec<Arc<dyn ErasedFilter>>,
        global: Vec<Arc<dyn ErasedFilter>>,
    ) -> (u16, &'static str) {
        let host = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
        let (route, global): (Box<[_]>, Box<[_]>) = (route.into(), global.into());
        let exception = NotFoundException::new("nothing").into();
        let response = exception_response(&route, &global, exception, &host).await;
        let content_type = response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let kind = if content_type.starts_with("text/") {
            "text"
        } else {
            "json"
        };
        (response.status().as_u16(), kind)
    }

    /// The error of a failing route filter goes once through the global filters, with its own status.
    #[tokio::test]
    async fn failing_filter_error_reaches_global_filters() {
        let route: Vec<Arc<dyn ErasedFilter>> = vec![Arc::new(Failing)];
        let global: Vec<Arc<dyn ErasedFilter>> = vec![Arc::new(CatchUnauthorized)];
        assert_eq!(respond(route, global).await, (401, "text"));
    }

    /// When the global filter fails too, or none matches, the default filter answers the last error.
    #[tokio::test]
    async fn failing_filter_error_falls_back_to_default() {
        let failing = || -> Vec<Arc<dyn ErasedFilter>> { vec![Arc::new(Failing)] };
        assert_eq!(respond(failing(), failing()).await, (401, "json"));
        assert_eq!(respond(failing(), Vec::new()).await, (401, "json"));
    }

    /// An exception no filter matches does not reach the global filters a second time.
    #[tokio::test]
    async fn unmatched_exception_goes_to_default() {
        let global: Vec<Arc<dyn ErasedFilter>> = vec![Arc::new(CatchUnauthorized)];
        assert_eq!(respond(Vec::new(), global).await, (404, "json"));
    }

    /// Pipe that records the kind of its argument.
    struct Kind(Log);

    impl PipeTransform for Kind {
        type Output = Value;

        /// Records the kind and returns the value.
        async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
            self.0.lock().unwrap().push(format!("{:?}", metadata.kind));
            Ok(value)
        }
    }

    /// A payload argument reads the whole data or one field, through the route-level pipes with the kind `Body`.
    #[tokio::test]
    async fn payload_arguments() {
        let log = Log::default();
        let host = ArgumentsHost::rpc(RpcMessage::new("p", json!({ "id": "7", "n": [1] })));
        let ctx = ExecutionContext::new(
            host,
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
        );
        let route_pipes: [Arc<dyn ErasedPipe>; 1] = [Arc::new(Kind(log.clone()))];
        let pipes = RoutePipes {
            pipes: &route_pipes,
        };
        let all = crate::payload().resolve(&ctx, pipes).await.unwrap();
        assert_eq!(all, json!({ "id": "7", "n": [1] }));
        let field = crate::payload_field("id").pipe(ParseIntPipe);
        assert_eq!(field.resolve(&ctx, pipes).await.unwrap(), 7_i64);
        let missing = crate::payload_field("none").resolve(&ctx, pipes).await;
        assert_eq!(missing.unwrap(), Value::Null);
        let typed = crate::payload_field("n").to::<Vec<u8>>();
        assert_eq!(typed.resolve(&ctx, pipes).await.unwrap(), [1]);
        assert_eq!(*log.lock().unwrap(), ["Body"; 4]);
    }

    /// A payload that is not an object has no fields, and an HTTP argument fails in an RPC context.
    #[tokio::test]
    async fn payload_edge_cases() {
        let host = ArgumentsHost::rpc(RpcMessage::new("p", json!([1])));
        let ctx = ExecutionContext::new(
            host,
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
        );
        let pipes = RoutePipes { pipes: &[] };
        let field = crate::payload_field("id").resolve(&ctx, pipes).await;
        assert_eq!(field.unwrap(), Value::Null);
        assert!(crate::body().resolve(&ctx, pipes).await.is_err());
        let http = number_context();
        assert!(crate::payload().resolve(&http, pipes).await.is_err());
    }

    /// Creates a custom context holding the number 3.
    fn number_context() -> ExecutionContext {
        ExecutionContext::new(
            ArgumentsHost::custom("test", 3_u8),
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
        )
    }

    /// `custom` goes through the route-level pipes, then its own, and can change type.
    #[tokio::test]
    async fn custom_argument() {
        let (ctx, log) = (number_context(), Log::default());
        let route_pipes: [Arc<dyn ErasedPipe>; 1] = [Arc::new(Kind(log.clone()))];
        let pipes = RoutePipes {
            pipes: &route_pipes,
        };
        let number = || custom(|ctx| ctx.switch_to_custom::<u8>().copied());
        assert_eq!(number().resolve(&ctx, pipes).await.unwrap(), json!(3));
        let own = Probe {
            name: "own",
            log: log.clone(),
        };
        let parsed = number().pipe(own).pipe(ParseIntPipe);
        assert_eq!(parsed.resolve(&ctx, pipes).await.unwrap(), 3_i64);
        assert_eq!(*log.lock().unwrap(), ["Custom", "Custom", "pipe own"]);
        assert_eq!(number().to::<u16>().resolve(&ctx, pipes).await.unwrap(), 3);
        let error = number().to::<String>().resolve(&ctx, pipes).await;
        let error = error.unwrap_err();
        assert_eq!(error.as_http().unwrap().get_status(), 400);
    }

    /// Errors of the closure and of serialization stop before the pipes; the latter is not an HTTP exception.
    #[tokio::test]
    async fn custom_argument_errors() {
        let (ctx, log) = (number_context(), Log::default());
        let route_pipes: [Arc<dyn ErasedPipe>; 1] = [Arc::new(Kind(log.clone()))];
        let pipes = RoutePipes {
            pipes: &route_pipes,
        };
        let wrong = custom(|ctx| ctx.switch_to_custom::<u16>().copied());
        assert!(wrong.resolve(&ctx, pipes).await.is_err());
        // JSON object keys must be strings.
        let unserializable = custom(|_| Ok(std::collections::HashMap::from([((1, 2), 3)])));
        let error = unserializable.resolve(&ctx, pipes).await.unwrap_err();
        assert!(error.as_http().is_none(), "{error}");
        assert!(log.lock().unwrap().is_empty());
    }

    /// `custom_typed` accepts values that are not JSON and skips the route-level pipes.
    #[tokio::test]
    async fn typed_argument() {
        /// Value that cannot be serialized.
        struct Session(u8);

        let (ctx, log) = (number_context(), Log::default());
        let route_pipes: [Arc<dyn ErasedPipe>; 1] = [Arc::new(Kind(log.clone()))];
        let pipes = RoutePipes {
            pipes: &route_pipes,
        };
        let session = custom_typed(|ctx| Ok(Arc::new(Session(*ctx.switch_to_custom::<u8>()?))));
        assert_eq!(session.resolve(&ctx, pipes).await.unwrap().0, 3);
        assert!(log.lock().unwrap().is_empty());
    }

    /// A value with one rule, for the detection of `Validate`: the number must be at least 5.
    #[derive(Debug)]
    struct Rule(u8);

    impl<'de> serde::Deserialize<'de> for Rule {
        /// Reads the number.
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            u8::deserialize(deserializer).map(Rule)
        }
    }

    impl pravel_common::Validate for Rule {
        /// Breaks the rule for a number under 5.
        fn validate(&self) -> Vec<String> {
            if self.0 < 5 {
                vec!["too small".to_owned()]
            } else {
                Vec::new()
            }
        }
    }

    /// Returns the 400 body of an error.
    fn body_of(error: &pravel_common::Exception) -> Value {
        match error.as_http().map(|http| http.get_response()) {
            Some(pravel_common::ExceptionBody::Json(body)) => body.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// PV-R7: the macro expression gives a validating source for a `Validate` output, the same source for any other,
    /// and keeps the decode error, the path parameters and the kind of context.
    #[tokio::test]
    async fn the_probe_validates_what_can_be_validated() {
        use crate::__private::{DetectValidate, SkipValidate, ValidateProbe};

        /// Writes the expression of the macro for a source.
        macro_rules! wrapped {
            ($source:expr) => {{
                let source = $source;
                let same = std::any::type_name_of_val(&source);
                let probe = &ValidateProbe::of(&source);
                let wrapped = probe.__pravel_validated(source);
                (std::any::type_name_of_val(&wrapped) == same, wrapped)
            }};
        }

        let host = ArgumentsHost::rpc(RpcMessage::new(
            "p",
            json!({ "n": 7, "low": 3, "list": [7, 3], "bad": "x" }),
        ));
        let ctx = ExecutionContext::new(
            host,
            Arc::new(HandlerInfo::new("run", Metadata::new())),
            Arc::new(ClassInfo::new("Probe", Metadata::new())),
        );
        let pipes = RoutePipes { pipes: &[] };
        let (plain, source) = wrapped!(crate::payload_field("n").to::<u8>());
        assert!(plain);
        assert_eq!(source.resolve(&ctx, pipes).await.unwrap(), 7);
        let (plain, source) = wrapped!(crate::payload_field("n").to::<Rule>());
        assert!(!plain);
        assert_eq!(source.resolve(&ctx, pipes).await.unwrap().0, 7);
        let (_, source) = wrapped!(crate::payload_field("low").to::<Rule>());
        let error = source.resolve(&ctx, pipes).await.unwrap_err();
        assert_eq!(
            body_of(&error),
            json!({ "statusCode": 400, "message": ["too small"], "error": "Bad Request" })
        );
        let (_, source) = wrapped!(crate::payload_field("list").to::<Vec<Rule>>());
        assert_eq!(
            body_of(&source.resolve(&ctx, pipes).await.unwrap_err())["message"],
            json!(["[1] too small"])
        );
        let (_, source) = wrapped!(crate::payload_field("low").to::<Option<Rule>>());
        assert!(source.resolve(&ctx, pipes).await.is_err());
        // A value that does not decode keeps the error of the decoding.
        let (_, validated) = wrapped!(crate::payload_field("bad").to::<Rule>());
        let decoded = crate::payload_field("bad")
            .to::<Rule>()
            .resolve(&ctx, pipes)
            .await;
        let error = validated.resolve(&ctx, pipes).await.unwrap_err();
        assert_eq!(error.to_string(), decoded.unwrap_err().to_string());
        // The wrapper tells what its source tells.
        let (_, source) = wrapped!(crate::param("id").to::<Rule>());
        assert_eq!(source.path_params(), ["id"]);
        let (_, source) = wrapped!(crate::custom_typed(|_| Ok(Rule(9))));
        assert_eq!(source.context_type(), None);
    }
}

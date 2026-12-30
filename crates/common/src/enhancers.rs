//! Traits implemented by guards, interceptors, pipes and exception filters.

use std::{borrow::Cow, future::Future, sync::Arc};

use serde_json::Value;

use crate::{ArgumentsHost, BoxFuture, Catch, Exception, ExecutionContext, Reply, Result};

/// A guard (`CanActivate`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a guard",
    note = "implement `CanActivate` for `{Self}`"
)]
pub trait CanActivate: Send + Sync + 'static {
    /// Decides whether the request may proceed (`canActivate`).
    /// `Ok(false)` becomes a 403; an error goes to the exception filters.
    fn can_activate(&self, ctx: &ExecutionContext) -> impl Future<Output = Result<bool>> + Send;
}

/// An interceptor (`NestInterceptor` in NestJS).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an interceptor",
    note = "implement `Interceptor` for `{Self}`"
)]
pub trait Interceptor: Send + Sync + 'static {
    /// Wraps the rest of the pipeline (`intercept`). Returning without calling `next.handle()` skips the handler.
    fn intercept(
        &self,
        ctx: &ExecutionContext,
        next: CallHandler<'_>,
    ) -> impl Future<Output = Result<Reply>> + Send;
}

/// A pipe (`PipeTransform`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a pipe for `{In}`",
    note = "implement `PipeTransform<{In}>` for `{Self}`"
)]
pub trait PipeTransform<In = Value>: Send + Sync + 'static {
    /// Type of the converted argument.
    type Output: Send + 'static;

    /// Validates or converts one handler argument (`transform`). An error prevents the handler from running.
    fn transform(
        &self,
        value: In,
        metadata: &ArgumentMetadata,
    ) -> impl Future<Output = Result<Self::Output>> + Send;

    /// Tells whether the pipe supplies a value when the request has none. Only documentation reads it.
    fn has_default(&self) -> bool {
        false
    }

    /// Makes the output straight from the bytes of a JSON body. `None`, the default, means that the pipe cannot,
    /// and `transform` must be given the parsed body. An error is the one that `transform` would give.
    #[doc(hidden)]
    fn decode_body(&self, _body: &[u8]) -> Option<Result<Self::Output>> {
        None
    }

    /// Tells whether `transform` returns its input, so that a pipe after this one may use `decode_body`.
    #[doc(hidden)]
    fn keeps_value(&self) -> bool {
        false
    }
}

/// An exception filter (`ExceptionFilter`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an exception filter",
    note = "implement `ExceptionFilter` for `{Self}`"
)]
pub trait ExceptionFilter: Send + Sync + 'static {
    /// Exception type handled by this filter, the argument of `@Catch()`. Use [`Exception`] to catch everything.
    type Exception: Catch;

    /// Reports whether this filter handles `exception`. Override it to catch several types.
    ///
    /// The filter is still skipped when `exception` cannot be viewed as `Self::Exception`, so a filter
    /// for several types normally uses [`Exception`] as its type.
    fn matches(&self, exception: &Exception) -> bool {
        Self::Exception::select(exception).is_some()
    }

    /// Turns the exception into a reply (`catch`). An error returned here goes straight to the default filter.
    fn catch(
        &self,
        exception: &Self::Exception,
        host: &ArgumentsHost,
    ) -> impl Future<Output = Result<Reply>> + Send;
}

impl<T: CanActivate> CanActivate for Arc<T> {
    /// Delegates to the shared guard.
    fn can_activate(&self, ctx: &ExecutionContext) -> impl Future<Output = Result<bool>> + Send {
        (**self).can_activate(ctx)
    }
}

impl<T: Interceptor> Interceptor for Arc<T> {
    /// Delegates to the shared interceptor.
    fn intercept(
        &self,
        ctx: &ExecutionContext,
        next: CallHandler<'_>,
    ) -> impl Future<Output = Result<Reply>> + Send {
        (**self).intercept(ctx, next)
    }
}

impl<In, T: PipeTransform<In>> PipeTransform<In> for Arc<T> {
    type Output = T::Output;

    /// Delegates to the shared pipe.
    fn transform(
        &self,
        value: In,
        metadata: &ArgumentMetadata,
    ) -> impl Future<Output = Result<Self::Output>> + Send {
        (**self).transform(value, metadata)
    }

    /// Asks the shared pipe.
    fn has_default(&self) -> bool {
        (**self).has_default()
    }
}

impl<T: ExceptionFilter> ExceptionFilter for Arc<T> {
    type Exception = T::Exception;

    /// Delegates to the shared filter.
    fn matches(&self, exception: &Exception) -> bool {
        (**self).matches(exception)
    }

    /// Delegates to the shared filter.
    fn catch(
        &self,
        exception: &Self::Exception,
        host: &ArgumentsHost,
    ) -> impl Future<Output = Result<Reply>> + Send {
        (**self).catch(exception, host)
    }
}

/// Continuation of the pipeline, handed to an interceptor (`CallHandler`).
pub struct CallHandler<'a> {
    next: &'a dyn NextHandler,
}

impl<'a> CallHandler<'a> {
    /// Wraps the next pipeline step. Called by the framework and by interceptor unit tests.
    pub fn new(next: &'a dyn NextHandler) -> Self {
        Self { next }
    }

    /// Runs the next interceptor or the handler (`handle`). Each call runs it again.
    /// Fails with whatever the inner steps return.
    pub fn handle(&self) -> BoxFuture<'_, Result<Reply>> {
        self.next.call()
    }
}

/// One step of the pipeline, as seen from an interceptor. Implement it to unit test an interceptor.
pub trait NextHandler: Send + Sync {
    /// Runs the wrapped step once and returns its reply or error.
    fn call(&self) -> BoxFuture<'_, Result<Reply>>;
}

/// Describes the argument a pipe is processing (`ArgumentMetadata`). Build one with [`ArgumentMetadata::new`], for
/// example in the unit tests of a pipe.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct ArgumentMetadata {
    /// Where the argument comes from (`type` in NestJS).
    pub kind: ParamType,
    /// Name passed to the parameter, such as `id` in `param("id")`. `None` when the whole source is read.
    pub data: Option<Cow<'static, str>>,
}

impl ArgumentMetadata {
    /// Describes an argument of the given kind, optionally named (`{ type, data }` in NestJS).
    pub fn new(kind: ParamType, data: Option<Cow<'static, str>>) -> Self {
        Self { kind, data }
    }
}

/// Source of a handler argument (`Paramtype`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    /// Request body.
    Body,
    /// Query string.
    Query,
    /// Path parameter.
    Param,
    /// Request header.
    Header,
    /// Anything else.
    Custom,
}

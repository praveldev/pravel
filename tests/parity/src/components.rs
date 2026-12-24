//! Guards, interceptors, pipes and filters that record their calls or run a closure.

use std::{
    marker::PhantomData,
    sync::{Arc, Mutex},
};

use pravel::{BoxFuture, Catch, prelude::*};

/// Shared list of events, in call order.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    /// Creates an empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an event.
    pub fn push(&self, event: impl Into<String>) {
        self.0.lock().unwrap().push(event.into());
    }

    /// Returns the events recorded so far.
    pub fn events(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// Returns the events recorded so far and empties the list.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }

    /// Creates a guard that records `name` and allows the request.
    pub fn guard(&self, name: &'static str) -> impl CanActivate + use<> {
        let log = self.clone();
        guard(move |_| {
            log.push(name);
            Ok(true)
        })
    }

    /// Creates an interceptor that records `name before` and `name after` around the inner steps.
    pub fn interceptor(&self, name: &'static str) -> impl Interceptor + use<> {
        let log = self.clone();
        interceptor(move |_, next| {
            let log = log.clone();
            Box::pin(async move {
                log.push(format!("{name} before"));
                let result = next.handle().await;
                log.push(format!("{name} after"));
                result
            })
        })
    }

    /// Creates a pipe that records `name` and returns its input.
    pub fn pipe(&self, name: &'static str) -> RecordingPipe {
        RecordingPipe {
            name,
            log: self.clone(),
            show_argument: false,
        }
    }

    /// Creates a pipe that records `name(argument)` and returns its input.
    pub fn pipe_showing_argument(&self, name: &'static str) -> RecordingPipe {
        RecordingPipe {
            show_argument: true,
            ..self.pipe(name)
        }
    }

    /// Creates a filter on `E` that records `name` and answers with `name`, without a status.
    pub fn filter<E: Catch + Sync>(&self, name: &'static str) -> impl ExceptionFilter + use<E> {
        let log = self.clone();
        filter(move |_: &E, _| {
            log.push(name);
            Ok(Reply::data(name))
        })
    }

    /// Creates a handler without arguments that records `handler` and answers `"ok"`.
    pub fn handler(
        &self,
    ) -> impl Fn(Arc<TestController>) -> BoxFuture<'static, Result<&'static str>> + Send + Sync + use<>
    {
        let log = self.clone();
        move |_| {
            log.push("handler");
            Box::pin(async { Ok("ok") })
        }
    }
}

/// Pipe that records its name. Created by [`Log::pipe`].
pub struct RecordingPipe {
    name: &'static str,
    log: Log,
    show_argument: bool,
}

impl PipeTransform for RecordingPipe {
    type Output = Value;

    /// Records the name, with the argument name when asked to, and returns the value unchanged.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Value> {
        let argument = metadata.data.as_deref().unwrap_or_default();
        self.log.push(match self.show_argument {
            true => format!("{}({argument})", self.name),
            false => self.name.to_owned(),
        });
        Ok(value)
    }
}

/// Guard running a closure. Created by [`guard()`].
pub struct Guard<F>(F);

/// Creates a guard from a closure.
pub fn guard<F>(f: F) -> Guard<F>
where
    F: Fn(&ExecutionContext) -> Result<bool> + Send + Sync + 'static,
{
    Guard(f)
}

impl<F> CanActivate for Guard<F>
where
    F: Fn(&ExecutionContext) -> Result<bool> + Send + Sync + 'static,
{
    /// Calls the closure and returns its decision or error.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        (self.0)(ctx)
    }
}

/// Interceptor running a closure. Created by [`interceptor()`].
pub struct FnInterceptor<F>(F);

/// Creates an interceptor from a closure returning a boxed future.
pub fn interceptor<F>(f: F) -> FnInterceptor<F>
where
    F: for<'a> Fn(&'a ExecutionContext, CallHandler<'a>) -> BoxFuture<'a, Result<Reply>>
        + Send
        + Sync
        + 'static,
{
    FnInterceptor(f)
}

impl<F> Interceptor for FnInterceptor<F>
where
    F: for<'a> Fn(&'a ExecutionContext, CallHandler<'a>) -> BoxFuture<'a, Result<Reply>>
        + Send
        + Sync
        + 'static,
{
    /// Calls the closure and returns its reply or error.
    async fn intercept(&self, ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        (self.0)(ctx, next).await
    }
}

/// Filter on `E` running a closure. Created by [`filter()`].
pub struct Filter<E, F> {
    catch: F,
    exception: PhantomData<fn() -> E>,
}

/// Creates a filter on `E` from a closure.
pub fn filter<E, F>(f: F) -> Filter<E, F>
where
    E: Catch,
    F: Fn(&E, &ArgumentsHost) -> Result<Reply> + Send + Sync + 'static,
{
    Filter {
        catch: f,
        exception: PhantomData,
    }
}

impl<E, F> ExceptionFilter for Filter<E, F>
where
    E: Catch + Sync,
    F: Fn(&E, &ArgumentsHost) -> Result<Reply> + Send + Sync + 'static,
{
    type Exception = E;

    /// Calls the closure and returns its reply or error.
    async fn catch(&self, exception: &E, host: &ArgumentsHost) -> Result<Reply> {
        (self.catch)(exception, host)
    }
}

/// Controller without state. Tests describe its routes and pass them as the injectables.
pub struct TestController;

impl Controller for TestController {
    type Injectables = ControllerBuilder<Self>;

    /// Returns the routes described by the test.
    fn routes(routes: ControllerBuilder<Self>) -> ControllerBuilder<Self> {
        routes
    }
}

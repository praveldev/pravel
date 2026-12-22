//! Controller methods as route handlers.

use std::{future::Future, sync::Arc};

use pravel_common::{BoxFuture, Exception, ExecutionContext, IntoReply, Reply, Result};

use crate::{ParamSources, RoutePipes, TypeRef, pipeline::ErasedEndpoint};

/// A controller method usable as a route handler: `async fn(self: Arc<Self>, ...) -> Result<impl Serialize, _>`
/// with up to 8 arguments. For an `&self` method, pass a closure:
/// `|c: Arc<CatsController>, id: i64| async move { c.find_one(id).await }`.
///
/// The handler name reported by `ctx.get_handler()` is the function name. A closure has none and is reported as
/// `{{closure}}`: name such a route with `RouteBuilder::name`.
#[diagnostic::on_unimplemented(
    message = "this function is not a valid handler for the declared params",
    note = "expected `async fn(self: Arc<Controller>, ...params) -> Result<impl Serialize, _>`"
)]
pub trait Handler<C, Args>: sealed::Sealed<C, Args> + Send + Sync + 'static {
    /// Calls the controller method and converts its result into a reply. Fails with the method's own error.
    fn call(&self, controller: Arc<C>, args: Args) -> impl Future<Output = Result<Reply>> + Send;

    /// Returns the type inside the `Ok` of the function, for documentation.
    fn returns(&self) -> TypeRef;
}

/// Private building block of the sealed trait [`Handler`].
mod sealed {
    /// Implemented for the functions that [`Handler`](super::Handler) accepts and for nothing else.
    pub trait Sealed<C, Args> {}
}

/// Implements [`Handler`] for functions with the given number of arguments.
macro_rules! impl_handler {
    ($($arg:ident)*) => {
        impl<Ctl, Func, Fut, Out, Err, $($arg,)*> sealed::Sealed<Ctl, ($($arg,)*)> for Func
        where
            Ctl: Send + Sync + 'static,
            $($arg: Send + 'static,)*
            Func: Fn(Arc<Ctl>, $($arg),*) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<Out, Err>> + Send,
            Out: IntoReply + Send + 'static,
            Err: Into<Exception> + Send,
        {
        }

        #[allow(non_snake_case)]
        impl<Ctl, Func, Fut, Out, Err, $($arg,)*> Handler<Ctl, ($($arg,)*)> for Func
        where
            Ctl: Send + Sync + 'static,
            $($arg: Send + 'static,)*
            Func: Fn(Arc<Ctl>, $($arg),*) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<Out, Err>> + Send,
            Out: IntoReply + Send + 'static,
            Err: Into<Exception> + Send,
        {
            /// Calls the function with the arguments spread out.
            async fn call(&self, controller: Arc<Ctl>, ($($arg,)*): ($($arg,)*)) -> Result<Reply> {
                self(controller, $($arg),*).await.map_err(Into::into)?.into_reply()
            }

            /// Returns the type of the value.
            fn returns(&self) -> TypeRef {
                TypeRef::of::<Out>()
            }
        }
    };
}

impl_handler!();
impl_handler!(A1);
impl_handler!(A1 A2);
impl_handler!(A1 A2 A3);
impl_handler!(A1 A2 A3 A4);
impl_handler!(A1 A2 A3 A4 A5);
impl_handler!(A1 A2 A3 A4 A5 A6);
impl_handler!(A1 A2 A3 A4 A5 A6 A7);
impl_handler!(A1 A2 A3 A4 A5 A6 A7 A8);

/// The innermost pipeline step: resolves the arguments, then calls the handler.
pub(crate) struct Endpoint<C, P, F> {
    pub(crate) controller: Arc<C>,
    pub(crate) params: P,
    pub(crate) handler: F,
}

impl<C, P, F> ErasedEndpoint for Endpoint<C, P, F>
where
    C: Send + Sync + 'static,
    P: ParamSources,
    F: Handler<C, P::Output>,
{
    /// Runs the pipes and the handler. Fails with the first pipe error or the handler's error.
    fn call<'a>(
        &'a self,
        ctx: &'a ExecutionContext,
        pipes: RoutePipes<'a>,
    ) -> BoxFuture<'a, Result<Reply>> {
        Box::pin(async move {
            let args = self.params.resolve(ctx, pipes).await?;
            self.handler.call(self.controller.clone(), args).await
        })
    }
}

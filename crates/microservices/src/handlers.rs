//! Declaring handlers of messages and events (`@MessagePattern`, `@EventPattern`, `@Ctx`).

use std::marker::PhantomData;

use pravel_common::{ContextType, ExecutionContext, InternalServerErrorException, Result};
use pravel_core::{ParamSource, RouteBuilder, RoutePipes, TransportTrigger};

use crate::{Pattern, transport::HandlerKind};

/// What a handler listens to. Found again by the router with `HandlerRegistry::compile::<Binding>`.
#[derive(Debug)]
pub(crate) struct Binding {
    /// The pattern the handler answers.
    pub(crate) pattern: Pattern,
    /// Whether it answers or is only told.
    pub(crate) kind: HandlerKind,
}

/// Starts a handler that answers messages (`@MessagePattern`).
///
/// The result is a route like those of HTTP: add arguments with `params`, enhancers with `use_guards` and the
/// like, and finish with `handler`. `http_code` does not exist on it.
pub fn message_pattern(pattern: impl Into<Pattern>) -> RouteBuilder<(), TransportTrigger> {
    declare(pattern.into(), HandlerKind::Message)
}

/// Starts a handler that is told about events and answers nothing (`@EventPattern`).
pub fn event_pattern(pattern: impl Into<Pattern>) -> RouteBuilder<(), TransportTrigger> {
    declare(pattern.into(), HandlerKind::Event)
}

/// Starts a route in an RPC context whose binding is a pattern.
fn declare(pattern: Pattern, kind: HandlerKind) -> RouteBuilder<(), TransportTrigger> {
    RouteBuilder::for_transport(ContextType::Rpc, Binding { pattern, kind })
}

/// Passes the transport's description of the message to the handler (`@Ctx()`), such as `TcpContext`.
/// Fails when the message came through a transport with another type. No pipe applies.
pub fn rpc_context<T: Clone + Send + Sync + 'static>() -> RpcContextArg<T> {
    RpcContextArg {
        context: PhantomData,
    }
}

/// Argument that reads the context a transport stored for the message. Created by [`rpc_context`].
pub struct RpcContextArg<T> {
    context: PhantomData<fn() -> T>,
}

impl<T: Clone + Send + Sync + 'static> ParamSource for RpcContextArg<T> {
    type Output = T;

    /// Returns the context of type `T`. Fails with an internal error when the transport stored another type, which
    /// reaches the caller as "Internal server error".
    async fn resolve(&self, ctx: &ExecutionContext, _pipes: RoutePipes<'_>) -> Result<T> {
        ctx.switch_to_rpc()?.get_context::<T>().ok_or_else(|| {
            InternalServerErrorException::new(format!(
                "the transport gave no context of type `{}`",
                std::any::type_name::<T>()
            ))
            .into()
        })
    }

    /// Reads an RPC context.
    fn context_type(&self) -> Option<ContextType> {
        Some(ContextType::Rpc)
    }
}

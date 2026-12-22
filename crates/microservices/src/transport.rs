//! The two traits a transport implements (`CustomTransportStrategy` and the client side of a transport).

use std::future::Future;

use pravel_common::{BoxFuture, Value};
use pravel_core::RunningServer;

use crate::{ClientError, MessageRouter, Pattern};

/// Whether a handler answers.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandlerKind {
    /// Answers a request (`@MessagePattern`).
    Message,
    /// Is only told about an event (`@EventPattern`).
    Event,
}

/// Server side of a transport (`CustomTransportStrategy`).
pub trait Transport: Send + Sized + 'static {
    /// Names where the transport will listen, such as `tcp://127.0.0.1:3001`, for the error when it cannot start.
    /// The default is `None`: a failure is then reported as `AppError::Io`.
    fn address(&self) -> Option<String> {
        None
    }

    /// Starts receiving and hands every message to `router`. The outer future resolves when the server is ready, for
    /// example once its port is bound; it may be dropped before. Fails when it cannot start.
    ///
    /// The inner future serves until `shutdown` resolves. It must then stop taking messages, finish those it has
    /// taken, send their answers, and only then resolve.
    fn listen(
        self,
        router: MessageRouter,
        shutdown: BoxFuture<'static, ()>,
    ) -> impl Future<Output = std::io::Result<RunningServer>> + Send + 'static;
}

/// Client side of a transport.
pub trait ClientTransport: Send + Sync + 'static {
    /// Connects unless it is connected already. Fails when the other side cannot be reached.
    fn connect(&self) -> impl Future<Output = Result<(), ClientError>> + Send;

    /// Sends a request, connecting first if needed, and waits for its first response. Dropping the future gives up.
    /// Fails with `Remote` when the service answers with an error.
    fn send(
        &self,
        pattern: Pattern,
        data: Value,
    ) -> impl Future<Output = Result<Value, ClientError>> + Send;

    /// Sends an event, connecting first if needed. Resolves when it is handed over, not when it is handled.
    fn emit(
        &self,
        pattern: Pattern,
        data: Value,
    ) -> impl Future<Output = Result<(), ClientError>> + Send;

    /// Fails pending requests with `Closed` and disconnects. A later `send` connects again.
    fn close(&self) -> impl Future<Output = ()> + Send;
}

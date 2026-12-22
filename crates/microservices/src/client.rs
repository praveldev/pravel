//! The client of another service (`ClientProxy`).

use std::{error::Error, fmt, future::Future, marker::PhantomData, time::Duration};

use pravel_common::{
    BoxFuture, OnApplicationShutdown, Result as PravelResult, RpcException, ShutdownSignal, Value,
};
use serde::{Serialize, de::DeserializeOwned};

use crate::{ClientTransport, Pattern};

/// Failure of a call to another service.
#[non_exhaustive]
#[derive(Debug)]
pub enum ClientError {
    /// The service answered with this error.
    Remote(RpcException),
    /// The service cannot be reached.
    Connect(std::io::Error),
    /// The connection was closed before the response arrived. The service may have handled the request.
    Closed,
    /// The data cannot be sent: not serializable, or larger than the transport allows.
    Encode(Box<dyn Error + Send + Sync>),
    /// The response does not have the expected type.
    Decode(Box<dyn Error + Send + Sync>),
    /// The call did not finish within the time limit of the client, see [`ClientProxy::with_timeout`]. The service
    /// may still handle the request.
    TimedOut,
}

impl fmt::Display for ClientError {
    /// Describes the failure.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remote(error) => write!(formatter, "the service answered with an error: {error}"),
            Self::Connect(error) => write!(formatter, "the service cannot be reached: {error}"),
            Self::Closed => {
                formatter.write_str("the connection was closed before the response arrived")
            }
            Self::Encode(error) => write!(formatter, "the data cannot be sent: {error}"),
            Self::Decode(error) => {
                write!(formatter, "the response has an unexpected type: {error}")
            }
            Self::TimedOut => formatter.write_str("the service did not answer in time"),
        }
    }
}

impl Error for ClientError {
    /// Returns the cause. `Remote` has none: its content belongs to the other service.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Remote(_) | Self::Closed | Self::TimedOut => None,
            Self::Connect(error) => Some(error),
            Self::Encode(error) => Some(&**error),
            Self::Decode(error) => Some(&**error),
        }
    }
}

/// [`ClientTransport`] with boxed futures, so that a [`ClientProxy`] does not name its transport.
trait ErasedClient: Send + Sync + 'static {
    /// See [`ClientTransport::connect`].
    fn connect(&self) -> BoxFuture<'_, Result<(), ClientError>>;
    /// See [`ClientTransport::send`].
    fn send(&self, pattern: Pattern, data: Value) -> BoxFuture<'_, Result<Value, ClientError>>;
    /// See [`ClientTransport::emit`].
    fn emit(&self, pattern: Pattern, data: Value) -> BoxFuture<'_, Result<(), ClientError>>;
    /// See [`ClientTransport::close`].
    fn close(&self) -> BoxFuture<'_, ()>;
}

impl<T: ClientTransport> ErasedClient for T {
    /// Boxes the future of the transport.
    fn connect(&self) -> BoxFuture<'_, Result<(), ClientError>> {
        Box::pin(ClientTransport::connect(self))
    }

    /// Boxes the future of the transport.
    fn send(&self, pattern: Pattern, data: Value) -> BoxFuture<'_, Result<Value, ClientError>> {
        Box::pin(ClientTransport::send(self, pattern, data))
    }

    /// Boxes the future of the transport.
    fn emit(&self, pattern: Pattern, data: Value) -> BoxFuture<'_, Result<(), ClientError>> {
        Box::pin(ClientTransport::emit(self, pattern, data))
    }

    /// Boxes the future of the transport.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(ClientTransport::close(self))
    }
}

/// Sends messages to one service (`ClientProxy`).
///
/// `S` names the service. In NestJS that is the token of `ClientsModule.register`; here tokens are types, so two
/// clients in one module need two names. An empty enum will do: `pub enum Math {}`.
pub struct ClientProxy<S> {
    transport: Box<dyn ErasedClient>,
    timeout: Option<Duration>,
    service: PhantomData<fn() -> S>,
}

impl<S> ClientProxy<S> {
    /// Creates a client. It connects on first use.
    pub fn new(transport: impl ClientTransport) -> Self {
        Self {
            transport: Box::new(transport),
            timeout: None,
            service: PhantomData,
        }
    }

    /// Limits the time of every `connect`, `send` and `emit`, connecting included. A call that takes longer fails with
    /// `ClientError::TimedOut`, and a late response is ignored. Without it there is no limit, as in NestJS.
    #[must_use]
    pub fn with_timeout(mut self, limit: Duration) -> Self {
        self.timeout = Some(limit);
        self
    }

    /// Waits for `call`, for at most the time limit of the client.
    async fn limited<T>(
        &self,
        call: impl Future<Output = Result<T, ClientError>>,
    ) -> Result<T, ClientError> {
        match self.timeout {
            None => call.await,
            Some(limit) => tokio::time::timeout(limit, call)
                .await
                .unwrap_or(Err(ClientError::TimedOut)),
        }
    }

    /// Connects now (`connect`). Call it in `on_application_bootstrap` to find a missing service at startup.
    /// Fails when the service cannot be reached.
    pub async fn connect(&self) -> Result<(), ClientError> {
        self.limited(self.transport.connect()).await
    }

    /// Sends a request and returns the response (`send`). Fails when the service cannot be reached, the connection
    /// drops, the service answers with an error, or the response is not an `R`.
    ///
    /// There is no time limit unless the client was made with [`with_timeout`](Self::with_timeout).
    pub async fn send<R: DeserializeOwned>(
        &self,
        pattern: impl Into<Pattern> + Send,
        data: impl Serialize + Send,
    ) -> Result<R, ClientError> {
        let data = encode(&data)?;
        let response = self
            .limited(self.transport.send(pattern.into(), data))
            .await?;
        serde_json::from_value(response).map_err(|error| ClientError::Decode(error.into()))
    }

    /// Sends an event (`emit`). Nothing happens before the future is awaited, unlike in NestJS.
    /// Resolves when the event is handed to the transport. Fails when the service cannot be reached, or with
    /// `TimedOut` when that takes longer than the time limit.
    pub async fn emit(
        &self,
        pattern: impl Into<Pattern> + Send,
        data: impl Serialize + Send,
    ) -> Result<(), ClientError> {
        let data = encode(&data)?;
        self.limited(self.transport.emit(pattern.into(), data))
            .await
    }

    /// Fails pending requests and disconnects (`close`). A later call connects again.
    pub async fn close(&self) {
        self.transport.close().await;
    }
}

/// Converts the data of a message to JSON.
fn encode(data: &impl Serialize) -> Result<Value, ClientError> {
    serde_json::to_value(data).map_err(|error| ClientError::Encode(Box::new(error)))
}

impl<S: 'static> OnApplicationShutdown for ClientProxy<S> {
    /// Closes the connection, after the servers have drained, so that running requests could use it.
    async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> PravelResult<()> {
        self.close().await;
        Ok(())
    }
}

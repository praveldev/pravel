//! Messages without a port: a transport and a client that talk through memory.

use std::net::{Ipv4Addr, SocketAddr};

use pravel_common::{BoxFuture, Value};
use pravel_core::{AppError, RunningServer, ShutdownHandle};
use pravel_microservices::{
    ClientError, ClientProxy, ClientTransport, MessageRouter, Microservice, Pattern,
    ResponsePacket, TcpContext, Transport,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

/// Whether the service can be called.
pub(crate) enum Slot {
    /// `listen` has not been reached yet.
    Starting,
    /// The service takes messages. `running` is held by every message that is being handled.
    Open {
        router: MessageRouter,
        running: mpsc::Sender<()>,
    },
    /// The service stopped taking messages.
    Closed,
}

/// The server side of the in-memory transport. It publishes the router instead of opening a port.
pub(crate) struct InMemoryServer(watch::Sender<Slot>);

impl InMemoryServer {
    /// Creates the server and the receiver through which clients find it.
    pub(crate) fn new() -> (Self, watch::Receiver<Slot>) {
        let (sender, receiver) = watch::channel(Slot::Starting);
        (Self(sender), receiver)
    }
}

impl Transport for InMemoryServer {
    /// Publishes the router, serves until shutdown, then stops taking messages and waits for the running ones.
    async fn listen(
        self,
        router: MessageRouter,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<RunningServer> {
        // Nothing is ever sent: `recv` returns `None` once every running message has dropped its sender.
        let (running, mut idle) = mpsc::channel::<()>(1);
        self.0.send_replace(Slot::Open { router, running });
        Ok(Box::pin(async move {
            shutdown.await;
            self.0.send_replace(Slot::Closed);
            idle.recv().await;
            Ok(())
        }))
    }
}

/// The address that handlers see as the caller, as over TCP on the same machine.
const PEER: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// The client side: calls the router of the service in a task of its own.
struct InMemoryClient {
    slot: watch::Receiver<Slot>,
}

impl InMemoryClient {
    /// Returns what a call needs, or `Closed` when the service is not open.
    fn open(&self) -> Result<(MessageRouter, mpsc::Sender<()>), ClientError> {
        // The sender goes away when the service has ended, even if it never got to say `Closed`.
        if self.slot.has_changed().is_err() {
            return Err(ClientError::Closed);
        }
        match &*self.slot.borrow() {
            Slot::Open { router, running } => Ok((router.clone(), running.clone())),
            Slot::Starting | Slot::Closed => Err(ClientError::Closed),
        }
    }
}

/// Returns the text of a pattern that `TcpContext::get_pattern` shows: a text itself, JSON text for anything else.
fn pattern_text(pattern: &Value) -> String {
    match pattern {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl ClientTransport for InMemoryClient {
    /// Succeeds while the service is open.
    async fn connect(&self) -> Result<(), ClientError> {
        self.open().map(drop)
    }

    /// Runs the handler in a task that outlives this future, and maps the answer as the TCP client does.
    async fn send(&self, pattern: Pattern, data: Value) -> Result<Value, ClientError> {
        let (router, running) = self.open()?;
        let pattern = pattern.value().clone();
        let context = TcpContext::new(pattern_text(&pattern), PEER);
        let task = tokio::spawn(async move {
            let _running = running;
            router.request(&pattern, data, context).await
        });
        let answer = match task.await {
            Ok(Ok(response)) => ResponsePacket::success(None, response),
            Ok(Err(error)) => ResponsePacket::failure(None, error),
            Err(_) => return Err(ClientError::Closed),
        };
        answer.into_result()
    }

    /// Resolves when every handler of the event has finished. A failing handler is logged, not reported.
    async fn emit(&self, pattern: Pattern, data: Value) -> Result<(), ClientError> {
        let (router, running) = self.open()?;
        let route = pattern.route().to_owned();
        let context = TcpContext::new(route.as_str(), PEER);
        let task = tokio::spawn(async move {
            let _running = running;
            router.event(&Value::String(route), data, context).await
        });
        task.await.map(drop).map_err(|_| ClientError::Closed)
    }

    /// Does nothing: there is no connection.
    async fn close(&self) {}
}

/// A microservice that runs in the background of a test.
pub struct TestMicroservice {
    clients: watch::Receiver<Slot>,
    shutdown: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

impl TestMicroservice {
    /// Creates a client that calls the service directly. Make as many as you need; `S` is the name of the service.
    pub fn client<S>(&self) -> ClientProxy<S> {
        ClientProxy::new(InMemoryClient {
            slot: self.clients.clone(),
        })
    }

    /// Stops the service: running messages finish, then the shutdown hooks run. Fails like `Microservice::listen`.
    /// Returns after the shutdown timeout of the application even when a handler still runs.
    /// Clients made before fail with `ClientError::Closed` from now on.
    pub async fn close(self) -> Result<(), AppError> {
        self.shutdown.shutdown();
        match self.task.await {
            Ok(result) => result,
            Err(_) => Err(AppError::Internal(
                "the task of the test microservice did not finish",
            )),
        }
    }
}

/// Runs `service` in the background and returns when it accepts messages. Fails when `init` fails.
pub(crate) async fn start<M: pravel_core::Module>(
    service: Microservice<M>,
    mut slot: watch::Receiver<Slot>,
) -> Result<TestMicroservice, AppError> {
    let shutdown = service.shutdown_handle();
    let task = tokio::spawn(service.listen());
    // The guard that `wait_for` returns is dropped here, before the next await.
    let ready = slot
        .wait_for(|slot| !matches!(slot, Slot::Starting))
        .await
        .is_ok();
    if !ready {
        // The application dropped the sender because it ended: the joined task has the real error.
        return match task.await {
            Ok(Err(error)) => Err(error),
            Ok(Ok(())) => Err(AppError::Internal(
                "the test microservice ended before it accepted messages",
            )),
            Err(_) => Err(AppError::Internal(
                "the task of the test microservice did not finish",
            )),
        };
    }
    Ok(TestMicroservice {
        clients: slot,
        shutdown,
        task,
    })
}

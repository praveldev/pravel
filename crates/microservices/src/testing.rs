//! Fixtures shared by the unit tests: a service with handlers of every behaviour the tests need, and a transport that
//! only hands out its router.

use std::{
    cell::{Cell, RefCell},
    net::SocketAddr,
    sync::Arc,
};

use pravel_common::{
    BeforeApplicationShutdown, BoxFuture, CanActivate, ExecutionContext, OnApplicationBootstrap,
    OnApplicationShutdown, Result, RpcException, ShutdownSignal, Value,
};
use pravel_core::{
    AppError, Controller, ControllerBuilder, Module, ModuleBuilder, RunningServer, ShutdownHandle,
    payload, payload_field,
};
use serde_json::json;
use tokio::{
    net::TcpListener,
    sync::{Semaphore, oneshot},
    task::JoinHandle,
};

use crate::{
    MessageRouter, TcpContext, TcpServer, Transport, create_microservice, event_pattern,
    message_pattern, rpc_context,
};

thread_local! {
    /// What happened in the current test. Each test runs on its own thread, and so do the tasks it spawns.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Handlers that wait take a permit from it; a test adds permits to let them go.
    static GATE: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    /// How many `gated` handlers run now, and the most that ran at once.
    static RUNNING: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Appends an event to the log of the current test.
pub(crate) fn record(event: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(event.into()));
}

/// Tells whether the log has the event, without clearing it.
pub(crate) fn log_contains(event: &str) -> bool {
    LOG.with_borrow(|log| log.iter().any(|logged| logged == event))
}

/// Returns the events so far and clears the log.
pub(crate) fn take_log() -> Vec<String> {
    LOG.take()
}

/// Lets `count` waiting handlers go.
pub(crate) fn release(count: usize) {
    GATE.with(|gate| gate.add_permits(count));
}

/// Returns how many `gated` handlers run now and the most that ran at once.
pub(crate) fn gated_running() -> (usize, usize) {
    RUNNING.get()
}

/// Waits for a permit of the gate, and never gives it back.
async fn pass_gate() {
    let gate = GATE.with(Arc::clone);
    if let Ok(permit) = gate.acquire().await {
        permit.forget();
    }
}

/// The module and controller of the tests.
pub(crate) struct Service;

impl Module for Service {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }

    /// Declares the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(self, ());
    }
}

impl Controller for Service {
    type Injectables = ();

    /// Declares one handler per behaviour.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("")
            .route(
                message_pattern("sum")
                    .params((payload().to::<Vec<i64>>(),))
                    .handler(Self::sum),
            )
            .route(
                message_pattern("echo")
                    .params((payload(),))
                    .handler(Self::echo),
            )
            .route(
                message_pattern("gated")
                    .params((payload(),))
                    .handler(Self::gated),
            )
            .route(message_pattern("rpc_text").handler(Self::rpc_text))
            .route(message_pattern("rpc_object").handler(Self::rpc_object))
            .route(message_pattern("io").handler(Self::io))
            .route(message_pattern("panic").handler(Self::panic))
            .route(
                message_pattern("big")
                    .params((payload().to::<usize>(),))
                    .handler(Self::big),
            )
            .route(
                message_pattern("ctx")
                    .params((rpc_context::<TcpContext>(),))
                    .handler(Self::ctx),
            )
            .route(message_pattern(json!({"cmd": "sum", "role": "x"})).handler(Self::object))
            .route(
                event_pattern("seen")
                    .params((payload_field("id"),))
                    .handler(Self::seen),
            )
            .route(event_pattern("fails").handler(Self::fails))
            .route(event_pattern("gated").handler(Self::event_gated))
    }
}

impl Service {
    /// Adds numbers.
    async fn sum(self: Arc<Self>, numbers: Vec<i64>) -> Result<i64> {
        Ok(numbers.iter().sum())
    }

    /// Returns its payload.
    async fn echo(self: Arc<Self>, data: Value) -> Result<Value> {
        Ok(data)
    }

    /// Waits for the gate, counting how many wait at once, and returns its payload.
    async fn gated(self: Arc<Self>, data: Value) -> Result<Value> {
        RUNNING.set({
            let (now, most) = RUNNING.get();
            (now + 1, most.max(now + 1))
        });
        pass_gate().await;
        RUNNING.set({
            let (now, most) = RUNNING.get();
            (now - 1, most)
        });
        Ok(data)
    }

    /// Fails with a text.
    async fn rpc_text(self: Arc<Self>) -> Result<()> {
        Err(RpcException::new("custom").into())
    }

    /// Fails with an object.
    async fn rpc_object(self: Arc<Self>) -> Result<()> {
        Err(RpcException::new(json!({"code": 7})).into())
    }

    /// Fails with an error whose text must not reach the caller.
    async fn io(self: Arc<Self>) -> Result<()> {
        Err(std::io::Error::other("secret-detail"))?;
        Ok(())
    }

    /// Panics.
    async fn panic(self: Arc<Self>) -> Result<()> {
        panic!("handler panic");
    }

    /// Returns a text of the given number of bytes.
    async fn big(self: Arc<Self>, size: usize) -> Result<String> {
        Ok("x".repeat(size))
    }

    /// Returns what the transport told about the message.
    async fn ctx(self: Arc<Self>, context: TcpContext) -> Result<Value> {
        Ok(json!({"pattern": context.get_pattern(), "peer": context.peer_address().to_string()}))
    }

    /// Answers for the object pattern.
    async fn object(self: Arc<Self>) -> Result<i64> {
        Ok(1)
    }

    /// Records the `id` of an event.
    async fn seen(self: Arc<Self>, id: Value) -> Result<()> {
        record(format!("seen {id}"));
        Ok(())
    }

    /// Fails.
    async fn fails(self: Arc<Self>) -> Result<()> {
        record("fails");
        Err(std::io::Error::other("event failed"))?;
        Ok(())
    }

    /// Waits for the gate, then records.
    async fn event_gated(self: Arc<Self>) -> Result<()> {
        pass_gate().await;
        record("event done");
        Ok(())
    }
}

/// A transport that gives its router to the test and serves until shutdown.
pub(crate) struct Capture(oneshot::Sender<MessageRouter>);

impl Capture {
    /// Creates the transport and the receiver of its router.
    pub(crate) fn new() -> (Self, oneshot::Receiver<MessageRouter>) {
        let (sender, receiver) = oneshot::channel();
        (Self(sender), receiver)
    }
}

impl Transport for Capture {
    /// Hands out the router.
    async fn listen(
        self,
        router: MessageRouter,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<RunningServer> {
        let _ = self.0.send(router);
        Ok(Box::pin(async move {
            shutdown.await;
            Ok(())
        }))
    }
}

/// An application that runs in the background.
pub(crate) struct Running {
    /// Stops the application.
    pub(crate) handle: ShutdownHandle,
    /// The task of `listen`.
    pub(crate) task: JoinHandle<std::result::Result<(), AppError>>,
}

impl Running {
    /// Stops the application and returns what `listen` returned.
    pub(crate) async fn stop(self) -> std::result::Result<(), AppError> {
        self.handle.shutdown();
        self.task
            .await
            .unwrap_or(Err(AppError::Internal("the task failed")))
    }
}

/// Starts `Service` with a transport that only gives out its router.
pub(crate) async fn router_of_service() -> (MessageRouter, Running) {
    pravel_core::__private::mark_started();
    let (transport, router) = Capture::new();
    let service = create_microservice::<Service>(transport).await.unwrap();
    let handle = service.shutdown_handle();
    let task = tokio::spawn(service.listen());
    let router = router.await.unwrap();
    (router, Running { handle, task })
}

/// Starts `Service` on a TCP port chosen by the system, after `configure` set the limits.
pub(crate) async fn tcp_service(
    configure: impl FnOnce(TcpServer) -> TcpServer,
) -> (SocketAddr, Running) {
    pravel_core::__private::mark_started();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = configure(TcpServer::from_listener(listener));
    let service = create_microservice::<Service>(server).await.unwrap();
    let handle = service.shutdown_handle();
    let task = tokio::spawn(service.listen());
    (address, Running { handle, task })
}

/// Guard that records its name and allows.
pub(crate) struct Named(pub(crate) &'static str);

impl CanActivate for Named {
    /// Records the name and allows.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        record(format!("guard {}", self.0));
        Ok(true)
    }
}

/// A module with an `app_guard`, three hooks and two handlers, to watch the order of things.
pub(crate) struct Hooked;

impl Module for Hooked {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }

    /// Declares the controller, the global guard and the hooks.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(self, ());
        module.app_guard(Named("app_guard"));
        module.on_application_bootstrap(self);
        module.before_application_shutdown(self);
        module.on_application_shutdown(self);
    }
}

impl OnApplicationBootstrap for Hooked {
    /// Records the hook.
    async fn on_application_bootstrap(&self) -> Result<()> {
        record("bootstrap");
        Ok(())
    }
}

impl BeforeApplicationShutdown for Hooked {
    /// Records the hook.
    async fn before_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
        record("before shutdown");
        Ok(())
    }
}

impl OnApplicationShutdown for Hooked {
    /// Records the hook.
    async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
        record("shutdown");
        Ok(())
    }
}

impl Controller for Hooked {
    type Injectables = ();

    /// Declares a message that waits for the gate and one that does not.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("")
            .route(message_pattern("slow").handler(Self::slow))
            .route(message_pattern("fast").handler(Self::fast))
    }
}

impl Hooked {
    /// Waits for the gate and records its end.
    async fn slow(self: Arc<Self>) -> Result<i64> {
        record("slow start");
        pass_gate().await;
        record("slow end");
        Ok(1)
    }

    /// Answers at once.
    async fn fast(self: Arc<Self>) -> Result<i64> {
        record("fast");
        Ok(2)
    }
}

/// Waits until the log has the event, at most five seconds.
pub(crate) async fn wait_for(event: &str) {
    let seen = async {
        while !LOG.with_borrow(|log| log.iter().any(|logged| logged == event)) {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    };
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(5), seen)
            .await
            .is_ok(),
        "{event} never happened"
    );
}

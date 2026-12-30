//! The macro-free form of the microservices, written out and run: a service with message and event
//! handlers, a gateway whose module owns a client, and a hybrid wiring through `connect_microservice`.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};

use pravel_common::{CanActivate, ExecutionContext, ParseIntPipe, Result};
use pravel_core::{
    Controller, ControllerBuilder, Export, Factory, Module, ModuleBuilder, NoHttp, payload,
    payload_field,
};
use pravel_microservices::{
    ClientError, ClientProxy, ConnectMicroservice, MicroserviceOptions, TcpClient, TcpContext,
    TcpServer, create_microservice, event_pattern, message_pattern, rpc_context,
};
use serde_json::json;
use tokio::{io::AsyncReadExt, net::TcpListener, time::timeout};

/// Counts the messages that reached a handler through the guard.
struct RolesGuard {
    seen: Mutex<usize>,
}

impl CanActivate for RolesGuard {
    /// Counts and allows.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        if let Ok(mut seen) = self.seen.lock() {
            *seen += 1;
        }
        Ok(true)
    }
}

/// Serves the math messages.
struct MathController {
    users: Mutex<Vec<(i64, String)>>,
}

impl Controller for MathController {
    type Injectables = (Arc<RolesGuard>,);

    /// Describes the handlers: two for messages and one for HTTP, which a microservice ignores.
    fn routes((roles_guard,): Self::Injectables) -> ControllerBuilder<Self> {
        ControllerBuilder::new("math")
            .use_guards(roles_guard)
            .route(
                message_pattern(json!({ "cmd": "sum" }))
                    .params((payload().to::<Vec<i64>>(),))
                    .handler(Self::sum),
            )
            .route(
                event_pattern("user_created")
                    .params((
                        payload_field("id").pipe(ParseIntPipe),
                        rpc_context::<TcpContext>(),
                    ))
                    .handler(Self::user_created),
            )
            .route(pravel_core::RouteBuilder::get("health").handler(Self::health))
    }
}

impl MathController {
    /// Adds numbers.
    async fn sum(self: Arc<Self>, numbers: Vec<i64>) -> Result<i64> {
        Ok(numbers.iter().sum())
    }

    /// Records a new user.
    async fn user_created(self: Arc<Self>, id: i64, context: TcpContext) -> Result<()> {
        if let Ok(mut users) = self.users.lock() {
            users.push((id, context.get_pattern().to_owned()));
        }
        Ok(())
    }

    /// Answers HTTP.
    async fn health(self: Arc<Self>) -> Result<&'static str> {
        Ok("ok")
    }
}

/// Owns the math controller and its guard.
struct MathModule {
    guard: Arc<RolesGuard>,
    controller: Arc<MathController>,
}

impl Module for MathModule {
    type Imports = ();

    /// Creates the guard and the controller.
    async fn create((): ()) -> Result<Self> {
        Ok(Self {
            guard: Arc::new(RolesGuard {
                seen: Mutex::new(0),
            }),
            controller: Arc::new(MathController {
                users: Mutex::new(Vec::new()),
            }),
        })
    }

    /// Declares the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.controller, (self.guard.clone(),));
    }
}

impl Export<MathController> for MathModule {
    /// Gives tests the controller.
    fn export(&self) -> Arc<MathController> {
        self.controller.clone()
    }
}

impl Export<RolesGuard> for MathModule {
    /// Gives tests the guard.
    fn export(&self) -> Arc<RolesGuard> {
        self.guard.clone()
    }
}

/// Names the client of the math service.
enum Math {}

/// The port of the math service. A module has no parameters, so the one test that needs it sets it here.
static MATH_PORT: AtomicU16 = AtomicU16::new(0);

/// Owns the client of the math service.
struct GatewayModule {
    math: Arc<ClientProxy<Math>>,
}

impl Module for GatewayModule {
    type Imports = ();

    /// Creates the client, which connects on first use. Never fails.
    async fn create((): ()) -> Result<Self> {
        let port = MATH_PORT.load(Ordering::SeqCst);
        Ok(Self {
            math: Arc::new(ClientProxy::new(TcpClient::new("127.0.0.1", port))),
        })
    }

    /// Closes the client on shutdown.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.on_application_shutdown(&self.math);
    }
}

impl Export<ClientProxy<Math>> for GatewayModule {
    /// Gives tests the client.
    fn export(&self) -> Arc<ClientProxy<Math>> {
        self.math.clone()
    }
}

/// A service with handlers, a client, and the messages between them.
#[test]
fn section_4_runs() {
    pravel_core::run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let service = create_microservice::<MathModule>(TcpServer::from_listener(listener))
            .await
            .unwrap();
        let controller = service.get::<MathController>();
        let guard = service.get::<RolesGuard>();
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());

        let proxy = ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port));
        let sum: i64 = proxy
            .send(json!({ "cmd": "sum" }), [1, 2, 3])
            .await
            .unwrap();
        assert_eq!(sum, 6);

        proxy
            .emit(json!({ "cmd": "x" }), json!({ "id": "1" }))
            .await
            .unwrap();
        proxy
            .emit("user_created", json!({ "id": "42" }))
            .await
            .unwrap();
        // A request after the events is answered after they were read, because one connection is in order.
        let _: i64 = proxy.send(json!({ "cmd": "sum" }), [0]).await.unwrap();
        timeout(Duration::from_secs(5), async {
            while controller
                .users
                .lock()
                .map(|users| users.len())
                .unwrap_or(0)
                == 0
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            *controller.users.lock().unwrap(),
            [(42, "user_created".to_owned())]
        );

        // A pattern without a handler: the text of NestJS, and no guard ran for it.
        let guarded = *guard.seen.lock().unwrap();
        let missing = proxy.send::<i64>("nothing", 1).await;
        match missing {
            Err(ClientError::Remote(error)) => {
                assert!(
                    error
                        .to_string()
                        .contains("There is no matching message handler")
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(*guard.seen.lock().unwrap(), guarded);

        proxy.close().await;
        handle.shutdown();
        timeout(Duration::from_secs(5), serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    });
}

/// The gateway module closes its client after the servers have drained, in `on_application_shutdown` (rule CL7).
#[test]
fn cl7_a_a_module_closes_its_client_on_shutdown() {
    pravel_core::run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        MATH_PORT.store(listener.local_addr().unwrap().port(), Ordering::SeqCst);
        let mut app = Factory::create_with_adapter::<GatewayModule, NoHttp>(NoHttp)
            .await
            .unwrap();
        app.init().await.unwrap();
        app.get::<ClientProxy<Math>>().connect().await.unwrap();
        let (mut stream, _) = listener.accept().await.unwrap();
        app.close().await.unwrap();
        let mut rest = Vec::new();
        let read = timeout(Duration::from_secs(5), stream.read_to_end(&mut rest))
            .await
            .unwrap();
        assert_eq!(read.unwrap(), 0);
    });
}

/// `connect_microservice` serves messages next to an application with another adapter; here `NoHttp` stands in.
#[test]
fn connect_microservice_serves_beside_an_app() {
    pravel_core::run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut app = Factory::create_with_adapter::<MathModule, NoHttp>(NoHttp)
            .await
            .unwrap();
        app.connect_microservice(
            MicroserviceOptions::new(TcpServer::from_listener(listener)).inherit_app_config(false),
        );
        let handle = app.shutdown_handle();
        let serving = tokio::spawn(app.serve_connected());
        let proxy = ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port));
        let sum: i64 = proxy.send(json!({ "cmd": "sum" }), [4, 5]).await.unwrap();
        assert_eq!(sum, 9);
        proxy.close().await;
        handle.shutdown();
        timeout(Duration::from_secs(5), serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    });
}

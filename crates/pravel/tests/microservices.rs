//! The `microservices` feature: what the prelude brings and `Factory::create_microservice`.

#![cfg(feature = "microservices")]
#![deny(warnings)]

use std::time::Duration;

use pravel::{AppError, prelude::*};
use serde_json::json;

/// Names the service of the test.
enum Math {}

/// A module whose controller answers one message.
struct MathModule;

impl Module for MathModule {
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

impl Controller for MathModule {
    type Injectables = ();

    /// Declares `sum`, with an argument and a context, using only names of the prelude.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("").route(
            message_pattern("sum")
                .params((payload().to::<Vec<i64>>(), rpc_context::<TcpContext>()))
                .handler(Self::sum),
        )
    }
}

impl MathModule {
    /// Adds numbers.
    async fn sum(self: Arc<Self>, numbers: Vec<i64>, _context: TcpContext) -> Result<i64> {
        Ok(numbers.iter().sum())
    }
}

/// `Factory::create_microservice`, `TcpServer`, `ClientProxy` and the errors of the prelude work together.
#[test]
fn a_microservice_answers_a_client() {
    pravel::run(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let service =
            Factory::create_microservice::<MathModule>(TcpServer::from_listener(listener))
                .await
                .unwrap();
        let handle = service.shutdown_handle();
        let serving = tokio::spawn(service.listen());
        let client = ClientProxy::<Math>::new(TcpClient::new("127.0.0.1", port));
        let sum: i64 = client.send("sum", [1, 2, 3]).await.unwrap();
        assert_eq!(sum, 6);
        match client.send::<i64>("nothing", json!(null)).await {
            Err(ClientError::Remote(error)) => assert!(error.to_string().contains("no matching")),
            other => panic!("{other:?}"),
        }
        client.close().await;
        handle.shutdown();
        let result: Result<(), AppError> = tokio::time::timeout(Duration::from_secs(5), serving)
            .await
            .unwrap()
            .unwrap();
        result.unwrap();
    });
}

/// `RpcException` and `ConnectMicroservice` are in the prelude.
#[test]
fn the_prelude_has_the_rest() {
    let exception = RpcException::new("no");
    assert_eq!(exception.to_string(), "no");
    /// Compiles only for a type that has `connect_microservice`.
    fn connects<T: ConnectMicroservice>() {}
    connects::<App<MathModule, AxumAdapter>>();
    let _ = payload_field;
    let _: Option<Microservice<MathModule>> = None;
}

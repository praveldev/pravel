//! The testing module as a microservice over a real socket: rule TM3 of 0.4.
//!
//! `create_microservice` takes any transport, so a test can still cross a socket when it wants to.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pravel::prelude::*;
use pravel_parity::*;
use pravel_testing::Test;
use serde_json::json;
use tokio::net::TcpListener;

/// A setting that the handler multiplies with.
struct Factor(i64);

/// Multiplies by the factor of the application.
#[injectable]
struct MulController {
    factor: Arc<Factor>,
}

#[controller("mul")]
impl MulController {
    /// Answers the number times the factor.
    #[message_pattern("mul")]
    async fn mul(&self, #[payload] number: i64) -> Result<i64> {
        Ok(number * self.factor.0)
    }
}

/// Serves the handler with a factor of 2.
#[module(
    controllers = [MulController],
    providers = [{ provide: Factor, use_value: Factor(2) }],
)]
struct MulModule;

/// TM3-b: `create_microservice` with `TcpServer::from_listener` answers over TCP, with the overrides of the test.
#[tokio::test]
async fn tm3_b_a_microservice_over_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = Test::create_testing_module::<MulModule>()
        .override_provider::<Factor>()
        .use_value(Arc::new(Factor(10)))
        .compile()
        .await
        .unwrap()
        .create_microservice(TcpServer::from_listener(listener));
    let handle = service.shutdown_handle();
    let serving = tokio::spawn(service.listen());

    let mut raw = Raw::connect(address).await;
    raw.send(&request(json!("mul"), json!(4))).await;
    assert_eq!(raw.read_packet().await, response(json!(40)));
    // An open connection would keep the server waiting for it to finish.
    drop(raw);
    handle.shutdown();
    within("listen returns", serving).await.unwrap().unwrap();
}

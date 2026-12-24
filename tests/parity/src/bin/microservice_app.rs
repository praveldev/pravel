//! Child process of the signal test of a standalone microservice: serves messages until a signal arrives, then
//! prints the events of its lifecycle.
//!
//! It prints the address of its server first, then serves with shutdown hooks enabled, and prints the recorded
//! events and the error of `listen` when it has stopped. It exits with 1 when `listen` failed.
#![allow(clippy::unwrap_used)]

use std::{process::ExitCode, sync::Arc};

use pravel::prelude::*;
use pravel_parity::{Log, Node, Provider, Setup, TestController, create_with};
use tokio::net::TcpListener;

/// Serves the message `ping` and records the hooks of one provider.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode, AppError> {
    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |_, module| {
        let ping = message_pattern("ping").handler(events.handler());
        module.controller(
            &Arc::new(TestController),
            ControllerBuilder::new("").route(ping),
        );
        Provider::new("P", &events).register(module);
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("{}", listener.local_addr()?);
    let server = TcpServer::from_listener(listener);
    let mut service = create_with(
        setup.hooks(&log),
        Factory::create_microservice::<Node<'R'>>(server),
    )
    .await?;
    service.enable_shutdown_hooks();
    let result = service.listen().await;
    for event in log.events() {
        println!("{event}");
    }
    Ok(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("{error}");
            ExitCode::FAILURE
        }
    })
}

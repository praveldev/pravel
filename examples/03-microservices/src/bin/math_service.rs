//! The math microservice: serves messages over TCP until SIGINT or SIGTERM.
//!
//! Reads `MATH_SERVICE_HOST` and `MATH_SERVICE_PORT`; see `microservices::config::Config`.

use microservices::{config::Config, math::MathModule};
use pravel::prelude::*;

/// Installs the logger, then serves the messages. Fails when the port cannot be bound, or when serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    tracing_subscriber::fmt().init();
    let config = Config::from_env()?;
    let transport = TcpServer::new(config.service_host, config.service_port);
    let mut service = Factory::create_microservice::<MathModule>(transport).await?;
    service.enable_shutdown_hooks();
    service.listen().await
}

//! The hybrid application: HTTP and the math messages in one process.
//!
//! Reads `MATH_HTTP_PORT`, `MATH_SERVICE_HOST` and `MATH_SERVICE_PORT`; see `microservices::config::Config`.

use microservices::{config::Config, hybrid::HybridModule};
use pravel::prelude::*;

/// Installs the logger, then serves HTTP and TCP until SIGINT or SIGTERM. `listen` starts both servers and stops
/// both. Fails when a port cannot be bound, or when serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    tracing_subscriber::fmt().init();
    let config = Config::from_env()?;
    let mut app = Factory::create::<HybridModule>().await?;
    app.connect_microservice(TcpServer::new(config.service_host, config.service_port));
    app.enable_shutdown_hooks();
    app.listen(config.http_port).await
}

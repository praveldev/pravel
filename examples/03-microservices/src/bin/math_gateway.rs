//! The HTTP gateway: answers requests by asking the math service.
//!
//! Reads `MATH_HTTP_PORT`, `MATH_SERVICE_HOST` and `MATH_SERVICE_PORT`; see `microservices::config::Config`.

use microservices::{config::Config, gateway::GatewayModule};
use pravel::prelude::*;

/// Installs the logger, then serves HTTP until SIGINT or SIGTERM. Fails when initialization or serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    tracing_subscriber::fmt().init();
    let config = Config::from_env()?;
    let mut app = Factory::create::<GatewayModule>().await?;
    app.enable_shutdown_hooks();
    app.listen(config.http_port).await
}

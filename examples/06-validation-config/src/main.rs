//! Entry point of the sample.

use pravel::prelude::*;
use validation_config::app_module::AppModule;

/// Serves the application on `PORT`, 3000 by default, until SIGINT or SIGTERM. Fails when it cannot start.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    tracing_subscriber::fmt().init();
    let port = std::env::var("PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(3000);
    let mut app = Factory::create::<AppModule>().await?;
    app.enable_shutdown_hooks();
    app.listen(port).await
}

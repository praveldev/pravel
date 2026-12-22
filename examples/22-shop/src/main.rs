//! The shop: serves HTTP, and the messages of the fulfilment service.

use pravel::prelude::*;
use pravel_openapi::SwaggerModule;
use shop::{api, app_module::AppModule, config::Config, logging};

/// Serves the shop until SIGINT or SIGTERM. Fails when the environment is incomplete, the database cannot be
/// migrated, a port is taken, or serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    logging::init();
    let mut app = Factory::create::<AppModule>().await?;
    let config = app.get::<Config>();
    let address = config.tcp_address;
    app.connect_microservice(TcpServer::new(address.ip().to_string(), address.port()));
    app.enable_shutdown_hooks();
    SwaggerModule::setup("api", &mut app, api::document());
    app.listen(config.http_address).await
}

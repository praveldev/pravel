//! The fulfilment service: serves messages over TCP.

use std::io;

use pravel::prelude::*;
use pravel_config::{ConfigModuleOptions, ConfigService};
use shop::{
    fulfilment::{FulfilmentConfig, FulfilmentModule},
    logging,
};

/// Serves messages until SIGINT or SIGTERM. Fails when an address is invalid, the port is taken or serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    logging::init();
    // The transport is an argument of `create_microservice`, so its address is needed before the modules exist.
    let settings = ConfigService::load(&ConfigModuleOptions::new()).map_err(io::Error::other)?;
    let config: FulfilmentConfig = settings.read().map_err(io::Error::other)?;
    let address = config.tcp_address;
    let transport = TcpServer::new(address.ip().to_string(), address.port());
    let mut service = Factory::create_microservice::<FulfilmentModule>(transport).await?;
    service.enable_shutdown_hooks();
    service.listen().await
}

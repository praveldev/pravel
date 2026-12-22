//! Root module of the fulfilment service.

use std::time::Duration;

use pravel::prelude::*;
use pravel_config::ConfigFeature;

use super::{FulfilmentConfig, FulfilmentController, FulfilmentService};

/// How long the shop may take.
const LIMIT: Duration = Duration::from_secs(2);

/// Names the client of the shop.
pub enum Shop {}

/// Creates the client of the shop, which waits two seconds for a call. It connects on first use. Never fails.
pub async fn shop_client(config: Arc<FulfilmentConfig>) -> Result<ClientProxy<Shop>> {
    let address = config.shop_address;
    let transport = TcpClient::new(address.ip().to_string(), address.port());
    Ok(ClientProxy::new(transport).with_timeout(LIMIT))
}

/// Root module of the fulfilment service.
#[module(
    imports = [ConfigFeature<FulfilmentConfig>],
    controllers = [FulfilmentController],
    providers = [
        { provide: ClientProxy<Shop>, use_factory: shop_client, inject: [FulfilmentConfig] },
        FulfilmentService,
    ],
)]
pub struct FulfilmentModule;

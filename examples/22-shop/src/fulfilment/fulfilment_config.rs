//! Settings of the fulfilment service.

use std::net::SocketAddr;

use pravel_config::FromEnv;

/// Where the service listens, and where it finds the shop.
#[derive(Debug, Clone, FromEnv)]
pub struct FulfilmentConfig {
    /// Serves messages here.
    #[env("FULFILMENT_TCP_ADDRESS", default = "127.0.0.1:3002")]
    pub tcp_address: SocketAddr,
    /// Reports shipments here.
    #[env("SHOP_TCP_ADDRESS", default = "127.0.0.1:3001")]
    pub shop_address: SocketAddr,
}

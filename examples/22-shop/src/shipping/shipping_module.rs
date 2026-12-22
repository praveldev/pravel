//! Module of the shipping.

use pravel::prelude::*;

use super::{Fulfilment, ShippingClient, shipping_client::fulfilment_client};
use crate::config::{Config, ConfigModule};

/// Owns the client of the fulfilment service, and exports only the methods that the shop needs.
#[module(
    imports = [ConfigModule],
    providers = [
        { provide: ClientProxy<Fulfilment>, use_factory: fulfilment_client, inject: [Config] },
        ShippingClient,
    ],
    exports = [ShippingClient],
)]
pub struct ShippingModule;

//! Module of the orders.

use pravel::prelude::*;

use super::{OrdersController, OrdersService};
use crate::{database::DatabaseModule, shipping::ShippingModule};

/// Owns the orders.
#[module(
    imports = [DatabaseModule, ShippingModule],
    controllers = [OrdersController],
    providers = [OrdersService],
)]
pub struct OrdersModule;

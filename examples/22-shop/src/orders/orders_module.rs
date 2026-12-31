//! Module of the orders.

use pravel::prelude::*;
use pravel_orm::{OrmModule, Repository};

use super::{Order, OrderItem, OrdersController, OrdersService};
use crate::{database::MainDb, products::ProductStock, shipping::ShippingModule};

/// Owns the orders.
#[module(
    imports = [OrmModule<MainDb>, ShippingModule],
    controllers = [OrdersController],
    providers = [
        Repository<Order, MainDb>,
        Repository<OrderItem, MainDb>,
        ProductStock,
        OrdersService,
    ],
)]
pub struct OrdersModule;

//! The table `order_items`.

use pravel_openapi::{JsonSchema, schemars};
use pravel_orm::prelude::*;
use serde::Serialize;

/// One product of an order, with the price at the time of the order.
#[entity("order_items")]
#[derive(Serialize, JsonSchema)]
pub struct OrderItem {
    /// Id of the order. No answer shows it: the items stand inside their order.
    #[primary_key(auto_increment = false)]
    #[serde(skip)]
    pub order_id: i64,
    /// Id of the product.
    #[primary_key(auto_increment = false)]
    pub product_id: i64,
    /// Number of pieces.
    pub quantity: i64,
    /// Price of one piece in cents.
    pub price_cents: i64,
}

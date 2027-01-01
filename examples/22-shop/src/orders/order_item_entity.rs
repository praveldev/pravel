//! The table `order_items`.

use pravel_orm::prelude::*;

/// One product of an order, with the price at the time of the order.
#[entity("order_items")]
pub struct OrderItem {
    /// Id of the order. No answer shows it: the items stand inside their order.
    #[primary_key(auto_increment = false)]
    #[exclude]
    pub order_id: i64,
    /// Id of the product.
    #[primary_key(auto_increment = false)]
    pub product_id: i64,
    /// Number of pieces.
    pub quantity: i64,
    /// Price of one piece in cents.
    pub price_cents: i64,
}

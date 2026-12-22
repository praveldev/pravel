//! An order.

use pravel_openapi::JsonSchema;
use serde::Serialize;
use sqlx::FromRow;

/// An order without its items.
#[derive(Debug, Clone, Serialize, JsonSchema, FromRow)]
pub struct Order {
    /// Primary key.
    pub id: i64,
    /// `placed`, then `dispatched`.
    pub status: String,
    /// Where it goes.
    pub country: String,
    /// Price of the shipment in cents.
    pub shipping_cents: i64,
    /// Price of everything in cents, with the shipment.
    pub total_cents: i64,
    /// Number for tracking the parcel, once it is dispatched.
    pub tracking_code: Option<String>,
}

/// One product of an order, with the price at the time of the order.
#[derive(Debug, Clone, Serialize, JsonSchema, FromRow)]
pub struct OrderItem {
    /// Id of the product.
    pub product_id: i64,
    /// Number of pieces.
    pub quantity: i64,
    /// Price of one piece in cents.
    pub price_cents: i64,
}

/// An order with its items.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OrderDetails {
    /// The order. Its fields stand beside `items` in the answer.
    #[serde(flatten)]
    pub order: Order,
    /// What was ordered.
    pub items: Vec<OrderItem>,
}

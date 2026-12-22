//! What the shop and the fulfilment service say to each other: the patterns, and the data that goes with them.

use pravel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Event from the shop: an order is stored. Carries [`OrderPlaced`].
pub const ORDER_PLACED: &str = "order_placed";
/// Event from fulfilment: an order has left the warehouse. Carries [`ShipmentDispatched`].
pub const SHIPMENT_DISPATCHED: &str = "shipment_dispatched";
/// The `code` of the error that answers a quote for a country without delivery.
pub const COUNTRY_NOT_SERVED: &str = "COUNTRY_NOT_SERVED";

/// Returns the pattern of the request for a price. It carries [`QuoteShipping`], and [`ShippingQuote`] answers it.
pub fn quote_shipping() -> Value {
    json!({ "cmd": "quote_shipping" })
}

/// Asks what a shipment costs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteShipping {
    /// Two capital letters, such as `VN`.
    pub country: String,
    /// Number of pieces.
    pub quantity: i64,
}

/// The price of a shipment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShippingQuote {
    /// Price in cents.
    pub shipping_cents: i64,
}

/// An order that waits for its shipment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderPlaced {
    /// Id of the order.
    pub order_id: i64,
    /// Where it goes.
    pub country: String,
}

/// An order that has left the warehouse.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipmentDispatched {
    /// Id of the order.
    pub order_id: i64,
    /// Number for tracking the parcel.
    pub tracking_code: String,
}

//! The table `orders`. The column `created_at` is left to the database.

use pravel_openapi::{JsonSchema, schemars};
use pravel_orm::prelude::*;
use serde::Serialize;

/// An order without its items.
#[entity("orders")]
#[derive(Serialize, JsonSchema)]
pub struct Order {
    /// Primary key.
    #[primary_key]
    pub id: i64,
    /// Whose order it is. No answer shows it.
    #[serde(skip)]
    pub user_id: i64,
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

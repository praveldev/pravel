//! The table `orders`. The column `created_at` is left to the database.

use pravel_orm::prelude::*;

/// An order without its items.
#[entity("orders")]
pub struct Order {
    /// Primary key.
    #[primary_key]
    pub id: i64,
    /// Whose order it is. No answer shows it.
    #[exclude]
    pub user_id: i64,
    /// `placed`, then `dispatched`.
    #[column(default = "placed")]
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

//! The table `products`.

use pravel_openapi::{JsonSchema, schemars};
use pravel_orm::prelude::*;
use serde::Serialize;

/// Something that the shop sells.
#[entity("products")]
#[derive(Serialize, JsonSchema)]
pub struct Product {
    /// Primary key.
    #[primary_key]
    pub id: i64,
    /// Unique name.
    #[unique]
    pub name: String,
    /// Price of one piece in cents.
    pub price_cents: i64,
    /// Pieces that can still be sold.
    pub stock: i64,
}

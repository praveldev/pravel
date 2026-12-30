//! The table `products`.

use pravel_orm::prelude::*;
use serde::Serialize;

/// A row of `products`, and what the routes answer.
// Put `#[serde(skip_serializing)]` on a field that nobody may see.
#[entity("products")]
#[derive(Serialize)]
pub struct Product {
    #[primary_key]
    pub id: i64,
    #[unique]
    pub name: String,
    pub price: i64,
    pub stock: i64,
}

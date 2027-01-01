//! The table `products`.

use pravel_orm::prelude::*;

/// A row of `products`, and what the routes answer.
// Put `#[exclude]` on a field that no answer may show.
#[entity("products")]
pub struct Product {
    #[primary_key]
    pub id: i64,
    #[unique]
    pub name: String,
    pub price: i64,
    pub stock: i64,
}

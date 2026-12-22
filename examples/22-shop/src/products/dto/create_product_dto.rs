//! Body of `POST /products`.

use pravel_openapi::JsonSchema;
use pravel_validation::Validate;
use serde::Deserialize;

/// A new product. The rules are the ranges that the table allows.
#[derive(Debug, Deserialize, Validate, JsonSchema)]
pub struct CreateProductDto {
    /// Unique name.
    #[validate_by(|name| is_name(name), "name must have 1 to 200 characters")]
    pub name: String,
    /// Price of one piece in cents.
    #[min(0, message = "price_cents must be between 0 and 100000000")]
    #[max(100_000_000, message = "price_cents must be between 0 and 100000000")]
    pub price_cents: i64,
    /// Pieces that can be sold.
    #[min(0, message = "stock must not be negative")]
    pub stock: i64,
}

/// Tells whether a text is a name: not blank, without control characters, 200 characters at most.
fn is_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control) && name.chars().count() <= 200
}

//! Body of `POST /orders`.

use pravel_openapi::JsonSchema;
use pravel_validation::Validate;
use serde::Deserialize;

/// A new order.
#[derive(Debug, Deserialize, Validate, JsonSchema)]
pub struct CreateOrderDto {
    /// Two capital letters, such as `VN`.
    #[matches("^[A-Z]{2}$", message = "country must be two capital letters")]
    pub country: String,
    /// What is ordered.
    #[array_unique(|item: &OrderItemDto| item.product_id, message = "items must not contain a product twice")]
    #[array_max_size(50, message = "items must contain 1 to 50 products")]
    #[array_min_size(1, message = "items must contain 1 to 50 products")]
    pub items: Vec<OrderItemDto>,
}

/// One product of a new order.
#[derive(Debug, Deserialize, Validate, JsonSchema)]
pub struct OrderItemDto {
    /// Id of the product.
    pub product_id: i64,
    /// Number of pieces.
    #[min(1, message = "quantity must be between 1 and 1000")]
    #[max(1000, message = "quantity must be between 1 and 1000")]
    pub quantity: i64,
}

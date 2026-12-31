//! An order as `GET /orders/:id` answers it.

use pravel_validation::dto;

use super::{Order, OrderItem};

/// An order with its items.
#[dto(response)]
#[derive(Debug)]
pub struct OrderDetails {
    /// The order. Its fields stand beside `items` in the answer.
    #[serde(flatten)]
    pub order: Order,
    /// What was ordered.
    pub items: Vec<OrderItem>,
}

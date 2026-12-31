//! Creates orders and announces them.

use std::sync::atomic::{AtomicU32, Ordering};

use pravel::prelude::*;
use pravel_event_emitter::EventEmitter;
use pravel_validation::dto;

use super::{OrderCreated, OrderCreatedListener};

/// Body of `POST /orders`.
#[dto]
pub struct CreateOrderDto {
    /// What is ordered.
    #[is_not_empty]
    pub name: String,
}

/// Serves `/orders`.
pub struct OrdersController {
    events: Arc<EventEmitter>,
    listener: Arc<OrderCreatedListener>,
    last: AtomicU32,
}

#[controller("orders")]
impl OrdersController {
    /// Takes the emitter, and the listener to show what it heard.
    pub fn new(events: Arc<EventEmitter>, listener: Arc<OrderCreatedListener>) -> Self {
        Self {
            events,
            listener,
            last: AtomicU32::new(0),
        }
    }

    /// Creates an order and emits `order.created` without waiting for the listeners.
    #[post]
    pub fn create(&self, dto: CreateOrderDto) -> u32 {
        let order_id = self.last.fetch_add(1, Ordering::SeqCst) + 1;
        let event = OrderCreated {
            order_id,
            name: dto.name,
        };
        self.events.emit("order.created", event);
        order_id
    }

    /// Returns what the listener has heard.
    #[get("heard")]
    pub fn heard(&self) -> Vec<String> {
        self.listener.heard()
    }
}

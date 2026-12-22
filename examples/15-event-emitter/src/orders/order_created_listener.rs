//! The event and who hears it (`@OnEvent('order.created')`).

use std::sync::{Mutex, PoisonError};

use pravel::prelude::*;
use pravel_event_emitter::on_event;

/// An order was created. Each listener gets a clone.
#[derive(Clone)]
pub struct OrderCreated {
    /// Number of the order.
    pub order_id: u32,
    /// What was ordered.
    pub name: String,
}

/// Writes down what it hears.
pub struct OrderCreatedListener {
    heard: Mutex<Vec<String>>,
}

#[injectable]
impl OrderCreatedListener {
    /// Has heard nothing.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            heard: Mutex::new(Vec::new()),
        }
    }

    /// Returns what was heard.
    pub fn heard(&self) -> Vec<String> {
        self.heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Runs for every `order.created`, after `emit` has returned.
    #[on_event("order.created")]
    async fn handle(&self, event: OrderCreated) {
        let line = format!("order {}: {}", event.order_id, event.name);
        tracing::info!("{line}");
        self.heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
    }
}

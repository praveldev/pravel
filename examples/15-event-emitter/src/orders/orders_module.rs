//! Module of the orders feature.

use pravel::prelude::*;
use pravel_event_emitter::EventEmitterModule;

use super::{OrderCreatedListener, OrdersController};

/// Owns the orders. `EventEmitterModule` finds the listeners.
#[module(
    imports = [EventEmitterModule],
    controllers = [OrdersController],
    providers = [OrderCreatedListener],
)]
pub struct OrdersModule;

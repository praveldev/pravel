//! Module of the events feature.

use pravel::prelude::*;

use super::{EventsGateway, PageController};

/// Owns the gateway and the page. A gateway is listed in `controllers`.
#[module(controllers = [EventsGateway, PageController])]
pub struct EventsModule;

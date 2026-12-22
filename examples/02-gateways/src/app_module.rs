//! Root module.

use pravel::prelude::*;
use pravel_websockets::{WebSocketModule, WsServer};

use crate::events::EventsModule;

/// Root module. It exports the WebSocket server, so that `main` can attach it.
#[module(imports = [WebSocketModule, EventsModule], exports = [WsServer])]
pub struct AppModule;

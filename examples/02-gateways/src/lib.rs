//! A WebSocket gateway and the page that talks to it.
//!
//! The code lives in a library, so that both `main.rs` and the tests can use it.

pub mod app_module;
pub mod events;

use app_module::AppModule;
use pravel::prelude::*;
use pravel_websockets::{WsAdapter, WsServer};

/// Serves the gateways at `/ws` of the application (`app.useWebSocketAdapter`). Fails when the path or the settings
/// of the adapter are wrong.
pub fn attach_gateways(app: &mut App<AppModule, AxumAdapter>) -> Result<(), AppError> {
    let server = app.get::<WsServer>();
    WsAdapter::new("/ws").attach(app, server)
}

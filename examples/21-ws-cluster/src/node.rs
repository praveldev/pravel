//! One node: the application, its WebSocket server and the way it reaches the other nodes.

use std::error::Error;

use pravel::prelude::*;
use pravel_websockets::{MemoryBroker, MemorySessionStore, Recovery, WsAdapter, WsServer};
use tokio::net::TcpListener;

use crate::chat::ChatModule;

/// How the nodes of a deployment reach each other. Clones of `Memory` share one broker and one store.
#[derive(Clone)]
pub enum Link {
    /// Nodes in one process, for tests and for trying the example without Redis.
    Memory(MemoryBroker, MemorySessionStore),
    /// Nodes anywhere, through the Redis server at this URL.
    Redis(String),
}

impl Link {
    /// Creates a link whose clones are connected to each other in memory.
    pub fn memory() -> Self {
        Self::Memory(MemoryBroker::new(), MemorySessionStore::new())
    }

    /// Returns the adapter of `/ws` with this link's broker and a recovery that keeps sessions for two minutes.
    async fn adapter(&self) -> Result<WsAdapter, Box<dyn Error + Send + Sync>> {
        let adapter = WsAdapter::new("/ws");
        Ok(match self {
            Self::Memory(broker, store) => adapter
                .broker(broker.clone())
                .recovery(Recovery::new(store.clone())),
            Self::Redis(url) => {
                use pravel_websockets::{RedisBroker, RedisSessionStore};
                let broker = RedisBroker::connect(url, "chat").await?;
                let store = RedisSessionStore::connect(url, "chat").await?;
                adapter.broker(broker).recovery(Recovery::new(store))
            }
        })
    }
}

/// Runs one node on `listener` until SIGINT or SIGTERM. Fails when the link or the application cannot start.
pub async fn serve(listener: TcpListener, link: Link) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut app = Factory::create::<ChatModule>().await?;
    let server = app.get::<WsServer>();
    link.adapter().await?.attach(&mut app, server)?;
    app.enable_shutdown_hooks();
    Ok(app.listen(listener).await?)
}

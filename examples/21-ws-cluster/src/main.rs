//! Entry point: `ws-cluster 3000 3001` runs two nodes, `ws-cluster 3000` runs one.

use std::error::Error;

use tokio::net::TcpListener;
use ws_cluster::node::{Link, serve};

/// Starts a node on each port given, or on 3000 and 3001. With `REDIS_URL` the nodes talk through Redis and may run
/// in different processes; without it they share a broker in memory and must run in this one.
#[pravel::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    tracing_subscriber::fmt().init();
    let mut ports: Vec<u16> = std::env::args()
        .skip(1)
        .map(|port| port.parse())
        .collect::<Result<_, _>>()?;
    if ports.is_empty() {
        ports = vec![3000, 3001];
    }
    let link = std::env::var("REDIS_URL").map_or_else(|_| Link::memory(), Link::Redis);
    let mut nodes = tokio::task::JoinSet::new();
    for port in ports {
        let listener = TcpListener::bind(("127.0.0.1", port)).await?;
        nodes.spawn(serve(listener, link.clone()));
    }
    while let Some(done) = nodes.join_next().await {
        done??;
    }
    Ok(())
}

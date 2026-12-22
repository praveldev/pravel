//! T13: a factory takes something else than `inject` lists.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Setting.
struct Config;

/// Connection.
struct Pool;

/// Creates the pool.
async fn connect(_config: Arc<Config>) -> Result<Pool> {
    Ok(Pool)
}

/// Injects the wrong provider.
#[module(providers = [Database, { provide: Pool, use_factory: connect, inject: [Database] }])]
struct Root;

/// Never runs.
fn main() {}

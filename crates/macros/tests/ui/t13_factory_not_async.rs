//! T13: a factory that is not `async`.

use pravel::prelude::*;

/// Connection.
struct Pool;

/// Creates the pool.
fn connect() -> Result<Pool> {
    Ok(Pool)
}

/// Uses the factory.
#[module(providers = [{ provide: Pool, use_factory: connect }])]
struct Root;

/// Never runs.
fn main() {}

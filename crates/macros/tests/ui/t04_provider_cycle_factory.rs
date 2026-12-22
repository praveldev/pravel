//! T4: a factory and a class need each other.

use std::sync::Arc;

use pravel::prelude::*;

/// Needs [`Pool`].
struct Cats;

#[injectable]
impl Cats {
    /// Creates the provider.
    fn new(_other: Arc<Pool>) -> Self {
        Self
    }
}

/// Made by a factory.
struct Pool;

/// Creates the pool.
async fn connect(_cats: Arc<Cats>) -> Result<Pool> {
    Ok(Pool)
}

/// Lists both.
#[module(providers = [Cats, { provide: Pool, use_factory: connect, inject: [Cats] }])]
struct Root;

/// Never runs.
fn main() {}

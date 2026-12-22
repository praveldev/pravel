//! T4: a provider needs itself.

use std::sync::Arc;

use pravel::prelude::*;

/// Needs [`Cats`].
struct Cats;

#[injectable]
impl Cats {
    /// Creates the provider.
    fn new(_other: Arc<Cats>) -> Self {
        Self
    }
}

/// Lists it.
#[module(providers = [Cats])]
struct Root;

/// Never runs.
fn main() {}

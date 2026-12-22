//! T15: a module field with the type of a provider instead of `Arc` of it.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Takes the provider by value.
#[module(providers = [Clock])]
struct Root {
    /// Should be `Arc<Clock>`.
    clock: Clock,
}

/// Never runs.
fn main() {}

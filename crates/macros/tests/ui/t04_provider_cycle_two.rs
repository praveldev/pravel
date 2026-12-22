//! T4: two providers need each other.

use std::sync::Arc;

use pravel::prelude::*;

/// Needs [`Dogs`].
struct Cats;

#[injectable]
impl Cats {
    /// Creates the provider.
    fn new(_other: Arc<Dogs>) -> Self {
        Self
    }
}

/// Needs [`Cats`].
struct Dogs;

#[injectable]
impl Dogs {
    /// Creates the provider.
    fn new(_other: Arc<Cats>) -> Self {
        Self
    }
}

/// Lists both.
#[module(providers = [Cats, Dogs])]
struct Root;

/// Never runs.
fn main() {}

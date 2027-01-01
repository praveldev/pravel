//! IF-X1: `#[interface]` on a trait.

use pravel::prelude::*;

/// A service.
#[interface]
pub trait Clock: Send + Sync {
    /// Returns the seconds.
    fn now(&self) -> u64;
}

/// Never runs.
fn main() {}

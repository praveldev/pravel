//! T4: a provider needs an alias of itself.

use std::sync::Arc;

use pravel::prelude::*;

/// Gives the time.
trait Clock: Send + Sync {}

/// Needs [`Clock`].
struct SystemClock;

#[injectable]
impl SystemClock {
    /// Creates the clock.
    fn new(_other: Arc<dyn Clock>) -> Self {
        Self
    }
}

impl Clock for SystemClock {}

/// Lists the clock and its alias.
#[module(providers = [SystemClock, { provide: dyn Clock, use_existing: SystemClock }])]
struct Root;

/// Never runs.
fn main() {}

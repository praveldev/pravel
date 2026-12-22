//! T7: constructor parameters that are not providers.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Asks for a number.
struct Server;

#[injectable]
impl Server {
    /// Creates the server.
    fn new(_port: u16) -> Self {
        Self
    }
}

/// Asks for a good dependency first.
struct Timer;

#[injectable]
impl Timer {
    /// Creates the timer.
    fn new(_clock: Arc<Clock>, _seconds: u64) -> Self {
        Self
    }
}

/// Never runs.
fn main() {}

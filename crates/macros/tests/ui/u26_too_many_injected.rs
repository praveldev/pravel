//! U26: a factory with 17 providers.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Never called.
async fn connect() -> Result<u8> {
    Ok(1)
}

/// Asks for too many providers.
#[module(providers = [
    Clock,
    {
        provide: u8,
        use_factory: connect,
        inject: [
            Clock, Clock, Clock, Clock, Clock, Clock, Clock, Clock,
            Clock, Clock, Clock, Clock, Clock, Clock, Clock, Clock,
            u16,
        ],
    },
])]
struct Root;

/// Never runs.
fn main() {}

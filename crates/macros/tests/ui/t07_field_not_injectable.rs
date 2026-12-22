//! T7: fields of an `#[injectable]` struct that are not providers.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Has a number.
#[injectable]
struct Server {
    port: u16,
}

/// Has good dependencies around the bad one.
#[injectable]
struct Timer {
    clock: Arc<Clock>,
    seconds: u64,
    reflector: Reflector,
}

/// Has a provider without `Arc`.
#[injectable]
struct Pair(Arc<Clock>, Clock);

/// Never runs.
fn main() {}

//! U39: `#[injectable]` together with `#[module]`, in both orders.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Has `#[injectable]` above.
#[injectable]
#[module(providers = [Clock], exports = [Clock])]
struct Above;

/// Has `#[injectable]` below, and a path in front of it.
#[module(providers = [Clock])]
#[pravel::injectable]
struct Below {
    clock: Arc<Clock>,
}

/// Imports both modules, which causes no error.
#[module(imports = [Above, Below])]
struct Root;

/// Never runs.
fn main() {}

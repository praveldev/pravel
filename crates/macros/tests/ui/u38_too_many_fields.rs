//! U38: an `#[injectable]` struct with 17 fields. The module that lists it reports nothing.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Has too many dependencies.
#[injectable]
struct Service {
    clock_1: Arc<Clock>,
    clock_2: Arc<Clock>,
    clock_3: Arc<Clock>,
    clock_4: Arc<Clock>,
    clock_5: Arc<Clock>,
    clock_6: Arc<Clock>,
    clock_7: Arc<Clock>,
    clock_8: Arc<Clock>,
    clock_9: Arc<Clock>,
    clock_10: Arc<Clock>,
    clock_11: Arc<Clock>,
    clock_12: Arc<Clock>,
    clock_13: Arc<Clock>,
    clock_14: Arc<Clock>,
    clock_15: Arc<Clock>,
    clock_16: Arc<Clock>,
    /// One too many.
    clock_17: Arc<Clock>,
}

/// Lists the service.
#[module(providers = [Clock, Service])]
struct Root;

/// Never runs.
fn main() {}

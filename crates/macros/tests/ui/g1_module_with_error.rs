//! G1-c: an error in a module causes none in the module that uses it.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Has a wrong key.
#[module(provider = [Clock], exports = [Clock])]
struct ClockModule;

/// Uses the export of the module with the error.
#[module(imports = [ClockModule])]
struct Root {
    /// Comes from `ClockModule`.
    clock: Arc<Clock>,
}

/// Never runs.
fn main() {}

//! T20: `use_existing` for a trait without `Send + Sync`.

use pravel::prelude::*;

/// Gives the time. Lacks `Send + Sync`.
trait Clock {}

/// Clock of the machine.
#[injectable]
struct SystemClock;

impl Clock for SystemClock {}

/// Provides the clock as the trait.
#[module(providers = [SystemClock, { provide: dyn Clock, use_existing: SystemClock }])]
struct Root;

/// Never runs.
fn main() {}

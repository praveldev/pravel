//! T20: `use_class` for a trait without `Send + Sync`.

use pravel::prelude::*;

/// Gives the time. Lacks `Send + Sync`.
trait Clock {}

/// Clock of the machine.
#[injectable]
struct SystemClock;

impl Clock for SystemClock {}

/// Provides the clock as the trait.
#[module(providers = [{ provide: dyn Clock, use_class: SystemClock }])]
struct Root;

/// Never runs.
fn main() {}

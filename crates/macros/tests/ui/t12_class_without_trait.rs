//! T12: `use_class` and `use_existing` without the trait.

use pravel::prelude::*;

/// Gives the time.
trait Clock: Send + Sync {}

/// Clock of the machine.
#[injectable]
struct SystemClock;

/// Creates the clock for the trait.
#[module(providers = [{ provide: dyn Clock, use_class: SystemClock }])]
struct A;

/// Gives the clock another name.
#[module(providers = [SystemClock, { provide: dyn Clock, use_existing: SystemClock }])]
struct B;

/// Never runs.
fn main() {}

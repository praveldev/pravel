//! T6: a class behind a trait without `#[injectable]`.

use pravel::prelude::*;

/// Gives the time.
trait Clock: Send + Sync {}

/// Clock without the attribute.
struct SystemClock;

impl Clock for SystemClock {}

/// Lists it.
#[module(providers = [{ provide: dyn Clock, use_class: SystemClock }])]
struct Root;

/// Never runs.
fn main() {}

//! T8: a provider in `imports` next to a module.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Module without content.
#[module()]
struct Empty;

/// Confuses `imports` and `providers`.
#[module(imports = [Empty, Clock])]
struct Root;

/// Never runs.
fn main() {}

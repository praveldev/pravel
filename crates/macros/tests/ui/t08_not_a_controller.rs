//! T8: a provider in `controllers`.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Confuses `controllers` and `providers`.
#[module(controllers = [Database])]
struct Root;

/// Never runs.
fn main() {}

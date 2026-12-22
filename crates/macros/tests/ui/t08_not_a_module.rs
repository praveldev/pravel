//! T8: a provider in `imports`.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Confuses `imports` and `providers`.
#[module(imports = [Database])]
struct Root;

/// Never runs.
fn main() {}

//! U12: a module in `exports`.

use pravel::prelude::*;

/// Module without anything.
#[module()]
struct DatabaseModule;

/// Re-exports it.
#[module(imports = [DatabaseModule], exports = [DatabaseModule])]
struct Root;

/// Never runs.
fn main() {}

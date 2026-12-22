//! T3: an export that the module does not have.

use pravel::prelude::*;

/// Provider that the module does not have.
#[injectable]
struct Database;

/// Exports it without providing it.
#[module(exports = [Database])]
struct DatabaseModule;

/// Never runs.
fn main() {}

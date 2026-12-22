//! T6: a provider without `#[injectable]`.

use pravel::prelude::*;

/// Provider without the attribute.
struct Database;

/// Lists it.
#[module(providers = [Database])]
struct DatabaseModule;

/// Never runs.
fn main() {}

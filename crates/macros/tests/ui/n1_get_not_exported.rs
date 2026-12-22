//! N1: `get` of a provider that the module does not export.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Keeps the database to itself.
#[module(providers = [Database])]
struct DatabaseModule;

/// Asks for it.
fn read(module: &DatabaseModule) {
    module.get::<Database>();
}

/// Never runs.
fn main() {}

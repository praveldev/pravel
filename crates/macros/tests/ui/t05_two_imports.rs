//! T5: two imported modules export the same type.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Service that needs the database.
struct CatsService;

#[injectable]
impl CatsService {
    /// Creates the service.
    fn new(_database: Arc<Database>) -> Self {
        Self
    }
}

/// Exports a database.
#[module(providers = [Database], exports = [Database])]
struct FirstModule;

/// Exports another one.
#[module(providers = [Database], exports = [Database])]
struct SecondModule;

/// Imports both.
#[module(imports = [FirstModule, SecondModule], providers = [CatsService])]
struct CatsModule;

/// Never runs.
fn main() {}

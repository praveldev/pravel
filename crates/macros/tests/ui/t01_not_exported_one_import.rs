//! T1: the only imported module does not export the provider.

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

/// Forgets to export the database.
#[module(providers = [Database])]
struct DatabaseModule;

/// Needs it.
#[module(imports = [DatabaseModule], providers = [CatsService])]
struct CatsModule;

/// Never runs.
fn main() {}

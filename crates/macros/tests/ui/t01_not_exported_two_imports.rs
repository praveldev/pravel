//! T1: neither of two imported modules exports the provider.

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

/// Module without anything.
#[module()]
struct LogModule;

/// Needs the database.
#[module(imports = [DatabaseModule, LogModule], providers = [CatsService])]
struct CatsModule;

/// Never runs.
fn main() {}

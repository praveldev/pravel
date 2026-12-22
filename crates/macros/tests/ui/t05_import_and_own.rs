//! T5: a module provides a type that it also imports.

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
struct DatabaseModule;

/// Has its own as well.
#[module(imports = [DatabaseModule], providers = [Database, CatsService])]
struct CatsModule;

/// Never runs.
fn main() {}

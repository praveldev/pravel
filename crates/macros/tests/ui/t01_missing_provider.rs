//! T1: a provider that no module provides.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider that the module does not have.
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

/// Forgets the database.
#[module(providers = [CatsService])]
struct CatsModule;

/// Service with the database in a field.
#[injectable]
struct DogsService {
    database: Arc<Database>,
}

/// Forgets the database too.
#[module(providers = [DogsService])]
struct DogsModule;

/// Never runs.
fn main() {}

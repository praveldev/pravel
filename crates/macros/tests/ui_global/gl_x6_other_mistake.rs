//! A global module with a mistake in its lists still exports, so that its users report nothing.

use pravel::prelude::*;

/// Provider.
#[injectable]
pub struct Database;

/// Lists a provider twice.
#[global]
#[module(providers = [Database, Database], exports = [Database])]
pub struct DatabaseModule;

/// Uses it.
#[injectable]
pub struct Users {
    #[allow(dead_code)]
    database: Arc<Database>,
}

/// Module of the user.
#[module(imports = [DatabaseModule], providers = [Users])]
pub struct UsersModule;

/// Never runs.
fn main() {}

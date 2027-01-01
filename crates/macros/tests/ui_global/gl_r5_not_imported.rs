//! GL5: a global module sees another one only when it imports it.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// Global module.
#[global]
#[module(providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Uses it.
#[injectable]
pub struct Users {
    #[allow(dead_code)]
    database: Arc<Database>,
}

/// Does not import the module of the database.
#[global]
#[module(providers = [Users], exports = [Users])]
pub struct UsersModule;

/// Never runs.
fn main() {}

//! GL4: a module provides a type that is global too.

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

/// Has two sources.
#[module(providers = [Users, Database])]
pub struct UsersModule;

/// Never runs.
fn main() {}

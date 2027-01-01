//! GL4: two global modules export one type.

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

/// Another global module with the same provider.
#[global]
#[module(providers = [Database], exports = [Database])]
pub struct OtherModule;

/// Has two sources.
#[module(providers = [Users])]
pub struct UsersModule;

/// Never runs.
fn main() {}

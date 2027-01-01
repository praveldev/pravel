//! GL-X4: a global module with type parameters.

use pravel::prelude::*;

/// Provider.
#[injectable]
pub struct Database;

/// Generic module.
#[global]
#[module(providers = [Database], exports = [Database])]
pub struct DatabaseModule<T: Send + Sync + 'static>;

/// Imports it, as an ordinary module.
#[module(imports = [DatabaseModule<u8>], exports = [Database])]
pub struct AppModule;

/// Never runs.
fn main() {}

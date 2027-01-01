//! GL-X2: `#[global]` without `#[module]`, and on something that is no struct.

use pravel::prelude::*;

/// Not a module.
#[global]
pub struct Database;

/// Not a struct.
#[global]
pub fn connect() {}

/// Module.
#[module]
pub struct AppModule;

#[module]
#[global]
impl AppModule {}

/// Never runs.
fn main() {}

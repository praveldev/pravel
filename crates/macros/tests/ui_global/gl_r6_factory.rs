//! GL6: a cycle through a factory and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// The feature, which the global module imports.
#[module(providers = [{ provide: u8, use_factory: |_: Arc<Database>| async { Ok(1) }, inject: [Database] }])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

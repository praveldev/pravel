//! GL6: a cycle through a field of the module and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// The feature, which the global module imports.
#[module()]
pub struct FeatureModule {
    #[allow(dead_code)]
    database: Arc<Database>,
}

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

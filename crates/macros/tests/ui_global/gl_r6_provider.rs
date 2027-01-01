//! GL6: a cycle through a provider and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// Injects the global provider.
#[injectable]
pub struct Service {
    #[allow(dead_code)]
    database: Arc<Database>,
}

/// The feature, which the global module imports.
#[module(providers = [Service])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

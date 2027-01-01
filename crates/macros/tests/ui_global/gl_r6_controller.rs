//! GL6: a cycle through a controller and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// Injects the global provider.
#[controller("cats")]
impl Cats {
    fn constructor(database: Database);

    /// Reads the field.
    #[get]
    async fn find() -> usize {
        Arc::strong_count(&self.database)
    }
}

/// The feature, which the global module imports.
#[module(controllers = [Cats])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

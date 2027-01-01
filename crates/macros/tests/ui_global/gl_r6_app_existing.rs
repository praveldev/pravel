//! GL6: a cycle through an `APP_GUARD` with `use_existing` and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

impl CanActivate for Database {
    /// Allows every call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// The feature, which the global module imports.
#[module(providers = [{ provide: APP_GUARD, use_existing: Database }])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

//! GL6: a cycle through an `APP_GUARD` with `use_class` and a global module.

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

impl CanActivate for Service {
    /// Allows every call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// The feature, which the global module imports.
#[module(providers = [{ provide: APP_GUARD, use_class: Service }])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

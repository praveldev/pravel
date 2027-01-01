//! GL6: a cycle through a guard of a controller and a global module.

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

/// Uses the guard.
#[controller("cats")]
#[use_guards(Service)]
impl Cats {}

/// The feature, which the global module imports.
#[module(controllers = [Cats])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

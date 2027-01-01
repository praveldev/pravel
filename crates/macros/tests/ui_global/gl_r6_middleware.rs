//! GL6: a cycle through middleware and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

impl Middleware for Database {
    /// Calls the rest.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<pravel::HttpResponse> {
        Ok(next.run().await)
    }
}

/// The feature, which the global module imports.
#[module(middleware = [{ apply: [Database], for_routes: ["cats"] }])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

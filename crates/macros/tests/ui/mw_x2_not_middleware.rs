//! MW-X2: a guard as middleware.

use pravel::prelude::*;

/// Allows everything.
#[injectable]
struct AnyGuard;

impl CanActivate for AnyGuard {
    /// Allows the request.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Applies the guard.
#[module(providers = [AnyGuard], middleware = [{ apply: [AnyGuard], for_routes: ["cats"] }])]
struct AppModule;

/// Never runs.
fn main() {}

//! U11: a factory for a global component.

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

/// Creates the guard.
async fn guard() -> Result<AnyGuard> {
    Ok(AnyGuard)
}

/// Uses it directly.
#[module(providers = [{ provide: APP_GUARD, use_factory: guard }])]
struct Root;

/// Never runs.
fn main() {}

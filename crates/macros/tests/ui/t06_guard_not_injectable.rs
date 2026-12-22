//! T6: a guard without `#[injectable]`.

use pravel::prelude::*;

/// Allows everything.
struct AnyGuard;

impl CanActivate for AnyGuard {
    /// Allows the request.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
#[use_guards(AnyGuard)]
impl Cats {}

/// Lists the controller.
#[module(controllers = [Cats])]
struct CatsModule;

/// Never runs.
fn main() {}

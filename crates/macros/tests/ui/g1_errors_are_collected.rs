//! G1: every mistake in a controller is reported at once, and nothing about the module that lists it.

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

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
#[use_guards]
impl Cats {
    /// Has two routes.
    #[get("a")]
    #[get("b")]
    fn both(&self) {}

    /// Has a parameter without a source.
    #[get]
    fn find(&self, id: i64) -> i64 {
        id
    }

    /// Valid.
    #[get("ok")]
    #[use_guards(AnyGuard)]
    fn valid(&self) {}
}

/// Lists the controller.
#[module(controllers = [Cats])]
struct CatsModule;

/// Never runs.
fn main() {}

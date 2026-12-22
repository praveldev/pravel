//! U23: enhancers above `#[controller]` and outside a controller.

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

/// Key.
static ROLES: MetadataKey<u8> = MetadataKey::new("roles");

/// Controller without fields.
struct Cats;

#[use_guards(AnyGuard)]
#[controller]
impl Cats {}

/// Not a controller.
#[use_interceptors(AnyGuard)]
struct A;

/// Not a controller.
#[use_pipes(AnyGuard)]
struct B;

/// Not a controller.
#[use_filters(AnyGuard)]
struct C;

/// Not a controller.
#[set_metadata(ROLES, 1)]
struct D;

/// Never runs.
fn main() {}

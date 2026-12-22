//! U19: stacked `#[use_guards]`, and one metadata key twice.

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

#[controller]
#[use_guards(AnyGuard)]
#[use_guards(AnyGuard)]
impl Cats {
    /// Sets a key twice.
    #[get]
    #[set_metadata(ROLES, 1)]
    #[set_metadata(ROLES, 2)]
    fn all(&self) {}
}

/// Never runs.
fn main() {}

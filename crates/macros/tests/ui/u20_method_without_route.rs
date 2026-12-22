//! U20: attributes on a method without a route.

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
struct Cats;

#[controller]
impl Cats {
    /// Has an enhancer, a status and a source, but no route.
    #[use_guards(AnyGuard)]
    #[http_code(StatusCode::OK)]
    fn find(&self, #[param("id")] id: i64) -> i64 {
        id
    }
}

/// Never runs.
fn main() {}

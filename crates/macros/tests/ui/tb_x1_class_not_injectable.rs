//! TB-X1: `#[injectable]` on a trait implementation without `constructor`, for a struct that nothing makes injectable.

use pravel::prelude::*;

/// Has no attribute.
struct Guard;

#[injectable]
impl CanActivate for Guard {
    /// Lets everyone in.
    async fn can_activate(_ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Never runs.
fn main() {}

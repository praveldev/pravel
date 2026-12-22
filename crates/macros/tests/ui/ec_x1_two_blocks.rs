//! EC-X1: two blocks of an empty class, and neither has the `constructor`.

use pravel::prelude::*;

#[injectable]
impl CanActivate for Both {
    /// Lets everyone in.
    async fn can_activate(_ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

#[injectable]
impl Interceptor for Both {
    /// Does nothing.
    async fn intercept(_ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        next.handle().await
    }
}

/// Never runs.
fn main() {}

//! Interceptor that gives every successful reply the same shape.

use pravel::prelude::*;
use serde_json::json;

/// Wraps every successful reply in a `data` field.
#[injectable]
impl Interceptor for TransformInterceptor {
    fn constructor();

    /// Runs the handler, then wraps its data. Complete responses, such as streams, pass through unchanged.
    /// Fails when the handler fails or its data cannot be serialized.
    async fn intercept(_ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let reply = next.handle().await?;
        if !reply.is_data() {
            return Ok(reply);
        }
        reply.map_data(|data| json!({ "data": data }))
    }
}

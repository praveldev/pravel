//! A rule that depends on the request, which an attribute on a field cannot do.

use pravel::prelude::*;

/// Removes `email` from the answer unless the header `x-role` is `admin`.
#[injectable]
impl Interceptor for HideEmailInterceptor {
    fn constructor();

    /// Runs the handler, then removes the field. Fails when the handler fails or its data cannot be serialized.
    async fn intercept(ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let request = ctx.switch_to_http()?.get_request();
        let admin = request
            .headers()
            .get("x-role")
            .is_some_and(|role| role == "admin");
        let reply = next.handle().await?;
        if admin || !reply.is_data() {
            return Ok(reply);
        }
        reply.map_data(|mut data| {
            if let Some(object) = data.as_object_mut() {
                object.remove("email");
            }
            data
        })
    }
}

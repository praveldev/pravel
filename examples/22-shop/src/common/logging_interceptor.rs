//! One log line for each request.

use std::time::Instant;

use pravel::prelude::*;

/// Logs each request that passes the guards.
#[injectable]
impl Interceptor for LoggingInterceptor {
    /// Runs the handler, then logs method, path, time and failure. An HTTP exception is logged as its status only:
    /// its message may repeat what the client sent, such as a password. Fails like the handler.
    async fn intercept(ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let request = ctx.switch_to_http()?.get_request();
        let started = Instant::now();
        let reply = next.handle().await;
        let error = reply.as_ref().err().map(|error| match error.as_http() {
            Some(http) => http.get_status().to_string(),
            None => error.to_string(),
        });
        let (method, path) = (request.method(), request.uri().path());
        let ms = started.elapsed().as_millis() as u64;
        tracing::info!(%method, path, ms, error, "request");
        reply
    }
}

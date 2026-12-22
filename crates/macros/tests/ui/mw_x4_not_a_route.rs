//! MW-X4: entries of `for_routes` and `exclude` that are not routes, and a class that is not a controller.

use pravel::prelude::*;

/// Middleware without fields.
#[injectable]
struct LoggerMiddleware;

impl Middleware for LoggerMiddleware {
    /// Continues.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<pravel::HttpResponse> {
        Ok(next.run().await)
    }
}

/// Has numbers.
#[module(
    providers = [LoggerMiddleware],
    middleware = [{ apply: [LoggerMiddleware], exclude: [4], for_routes: [5] }],
)]
struct NumbersModule;

/// Names a provider instead of a controller.
#[module(
    providers = [LoggerMiddleware],
    middleware = [{ apply: [LoggerMiddleware], for_routes: [LoggerMiddleware] }],
)]
struct ClassModule;

/// Never runs.
fn main() {}

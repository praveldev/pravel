//! MW-X4: an unknown key, no `for_routes`, no `apply`, and an entry that is no binding.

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

/// Misspells `for_routes`, leaves it out, leaves out `apply`, and lists the class itself.
#[module(
    providers = [LoggerMiddleware],
    middleware = [
        { apply: [LoggerMiddleware], routes: ["cats"] },
        { apply: [LoggerMiddleware] },
        { for_routes: ["cats"] },
        LoggerMiddleware,
    ],
)]
struct AppModule;

/// Never runs.
fn main() {}

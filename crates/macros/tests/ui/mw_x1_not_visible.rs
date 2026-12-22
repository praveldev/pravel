//! MW-X1: middleware that the module neither provides nor imports.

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

/// Does not list the class in `providers`.
#[module(middleware = [{ apply: [LoggerMiddleware], for_routes: ["cats"] }])]
struct AppModule;

/// Never runs.
fn main() {}

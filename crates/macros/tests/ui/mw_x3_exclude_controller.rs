//! MW-X3: a controller in `exclude`.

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

/// Controller without fields.
#[injectable]
struct Cats;

#[controller("cats")]
impl Cats {}

/// Excludes the controller.
#[module(
    controllers = [Cats],
    providers = [LoggerMiddleware],
    middleware = [{ apply: [LoggerMiddleware], exclude: [Cats], for_routes: ["cats"] }],
)]
struct AppModule;

/// Never runs.
fn main() {}

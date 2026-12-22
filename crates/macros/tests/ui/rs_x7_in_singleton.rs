//! RS-X7: a singleton that asks for a request-scoped value.

use pravel::prelude::*;

/// Value of one request.
struct TenantDb;

#[injectable(scope = REQUEST)]
impl TenantDb {
    /// Creates the value.
    fn new() -> Self {
        Self
    }
}

/// Lives longer than the value.
#[injectable]
struct CatsService {
    _db: Arc<TenantDb>,
}

/// Provides both.
#[module(providers = [RequestProvider<TenantDb>, CatsService])]
struct AppModule;

/// Never runs.
fn main() {}

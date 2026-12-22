//! RS-X6: a module without the provider of a request-scoped value.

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

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Takes the value.
    #[get]
    fn index(&self, #[request_scoped] _db: Arc<TenantDb>) {}
}

/// Does not provide it.
#[module(controllers = [Cats])]
struct AppModule;

/// Never runs.
fn main() {}

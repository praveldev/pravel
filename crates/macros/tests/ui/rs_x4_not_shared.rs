//! RS-X4: a request-scoped value without `Arc`, and an `Arc` without the attribute.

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
    /// Takes the value itself.
    #[get("a")]
    fn owned(&self, #[request_scoped] _db: TenantDb) {}

    /// Forgets the attribute.
    #[get("b")]
    fn bare(&self, _db: Arc<TenantDb>) {}
}

/// Never runs.
fn main() {}

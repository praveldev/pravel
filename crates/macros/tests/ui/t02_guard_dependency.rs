//! T2: a guard needs a provider that the module does not have.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider that the module does not have.
#[injectable]
struct Database;

/// Guard with a dependency.
struct AuthGuard;

#[injectable]
impl AuthGuard {
    /// Creates the guard.
    fn new(_database: Arc<Database>) -> Self {
        Self
    }
}

impl CanActivate for AuthGuard {
    /// Allows the request.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
#[use_guards(AuthGuard)]
impl Cats {}

/// Forgets the database.
#[module(controllers = [Cats])]
struct CatsModule;

/// Never runs.
fn main() {}

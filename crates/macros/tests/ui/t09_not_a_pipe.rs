//! T9: `#[use_pipes]` with something else.

use pravel::prelude::*;

/// Implements no enhancer trait.
#[injectable]
struct Database;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Lists a provider.
    #[get]
    #[use_pipes(Database)]
    fn all(&self) {}
}

/// Never runs.
fn main() {}

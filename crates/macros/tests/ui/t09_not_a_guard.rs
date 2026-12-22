//! T9: `#[use_guards]` with something else.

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
    #[use_guards(Database)]
    fn all(&self) {}
}

/// Never runs.
fn main() {}

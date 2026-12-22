//! CD-X1: `#[apply]` without decorators.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
#[apply]
impl Cats {
    /// Has an empty list.
    #[get]
    #[apply()]
    fn index(&self) {}
}

/// Never runs.
fn main() {}

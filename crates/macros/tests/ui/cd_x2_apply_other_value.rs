//! CD-X2: `#[apply]` with something that is not a set of decorators.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
#[apply("roles")]
impl Cats {
    /// Has a number.
    #[get]
    #[apply(5)]
    fn index(&self) {}
}

/// Never runs.
fn main() {}

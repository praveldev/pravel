//! CD-X4: `#[apply]` on a parameter.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Has it on the parameter.
    #[get(":id")]
    fn index(&self, #[apply(Decorators::new())] id: i64) -> i64 {
        id
    }
}

/// Never runs.
fn main() {}

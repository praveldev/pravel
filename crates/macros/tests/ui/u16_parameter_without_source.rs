//! U16: a parameter of a message handler without an attribute.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Does not say where `id` comes from.
    #[message_pattern("find")]
    fn find(&self, id: i64) -> i64 {
        id
    }
}

/// Never runs.
fn main() {}

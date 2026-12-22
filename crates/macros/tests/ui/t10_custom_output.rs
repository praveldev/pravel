//! T10: a custom source gives another type than the parameter has.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Reads the raw value as a number.
    #[get]
    fn find(&self, #[custom(custom(|_| Ok(5)))] id: i64) -> i64 {
        id
    }
}

/// Never runs.
fn main() {}

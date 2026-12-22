//! T18: a pattern of a type that does not convert into `Pattern`.

use pravel::prelude::*;

/// Controller without fields.
struct Math;

#[controller]
impl Math {
    /// Listens to a number.
    #[message_pattern(5_u8)]
    fn sum(&self) {}
}

/// Never runs.
fn main() {}

//! T10: a pipe gives another type than the parameter has.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Reads a flag as a number.
    #[get(":id")]
    fn find(&self, #[param("id", ParseBoolPipe)] id: i64) -> i64 {
        id
    }
}

/// Never runs.
fn main() {}

//! U18: `#[param]` and `#[header]` without a name.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Forgets the name.
    #[get(":id")]
    fn find(&self, #[param] id: i64, #[header] role: String) -> String {
        format!("{id} {role}")
    }

    /// Gives a pipe instead of the name.
    #[get("a/:id")]
    fn piped(&self, #[param(ParseIntPipe)] id: i64) -> i64 {
        id
    }
}

/// Never runs.
fn main() {}

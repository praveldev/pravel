//! U17: two sources on a parameter, two routes on a method.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Reads `id` twice.
    #[get(":id")]
    fn find(
        &self,
        #[param("id")]
        #[query("id")]
        id: i64,
    ) -> i64 {
        id
    }

    /// Has two routes.
    #[get("a")]
    #[post("b")]
    fn both(&self) {}
}

/// Never runs.
fn main() {}

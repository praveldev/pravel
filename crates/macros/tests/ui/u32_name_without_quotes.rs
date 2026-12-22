//! U32: Names of request parts without quotes.

use pravel::prelude::*;

/// Controller with one route.
struct Cats;

#[controller]
impl Cats {
    /// Reads four values.
    #[get(":id")]
    fn index(
        &self,
        #[param(id)] _id: i64,
        #[query(page, ParseIntPipe)] _page: i64,
        #[body(name)] _name: String,
        #[header(accept)] _accept: String,
    ) {
    }
}

/// Never runs.
fn main() {}

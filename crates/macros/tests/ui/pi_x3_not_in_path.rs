//! PI-X3: a single value with another name than the parameter of the path.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Reads `:id` under another name.
    #[put(":id")]
    fn update(&self, cat_id: i64) -> i64 {
        cat_id
    }
}

/// Never runs.
fn main() {}

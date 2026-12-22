//! PI-X2: a single value that is not in the path.

#![allow(unused_variables)]

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Does not say that `name` is a part of the query.
    #[get]
    fn search(&self, name: String) {}

    /// Has a list of single values.
    #[post]
    fn create(&self, ids: Vec<i64>) {}
}

/// Never runs.
fn main() {}

//! PI-R4: a parameter without an attribute next to one that is already the whole body or query.

#![allow(unused_variables)]

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

/// A body.
#[derive(serde::Deserialize)]
struct Dto;

#[controller]
impl Cats {
    /// Has a body, and a parameter that would read it again.
    #[post]
    fn create(&self, #[body] a: Dto, b: Dto) {}

    /// Has a query, and a parameter that would read it again.
    #[get]
    fn find(&self, #[query] a: Dto, b: Dto) {}

    /// Valid: `a` is one field.
    #[put]
    fn update(&self, #[body("a")] a: Dto, b: Dto) {}
}

/// Never runs.
fn main() {}

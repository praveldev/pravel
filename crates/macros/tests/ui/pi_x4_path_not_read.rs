//! PI-X4: a body next to a parameter of the path that nothing reads.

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
    /// Forgets `:id`.
    #[put(":id")]
    fn update(&self, dto: Dto) {}
}

/// Never runs.
fn main() {}

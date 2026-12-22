//! PI-X1: two parameters that could be the body.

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
    /// Does not say which one is the body.
    #[post]
    fn create(&self, a: Dto, b: Dto) {}
}

/// Never runs.
fn main() {}

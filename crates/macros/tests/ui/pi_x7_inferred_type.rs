//! PI-X7: a type that cannot be read, without an attribute. The error is the one of the attribute, at the type.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

/// Does not implement `Deserialize`.
struct Dto;

#[controller]
impl Cats {
    /// Reads it from the body.
    #[post]
    fn create(&self, _dto: Dto) {}
}

/// Never runs.
fn main() {}

//! U15: route methods with a wrong receiver or with generics.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Takes itself by value.
    #[get("2")]
    fn by_value(self) {}

    /// Wants to change itself.
    #[get("3")]
    fn by_mutable_reference(&mut self) {}

    /// Has a generic parameter.
    #[get("4")]
    fn generic<T>(&self) {}
}

/// Never runs.
fn main() {}

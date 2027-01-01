//! IF6: a value of another type than the field, and a text for something that is no text.

use pravel::prelude::*;

/// Data.
#[interface]
pub struct A {
    #[default(true)]
    a: u8,
    #[default("x")]
    b: bool,
}

/// Never runs.
fn main() {}

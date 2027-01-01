//! IF-X11: an attribute that is written twice on a field.

use pravel::prelude::*;

/// Data.
#[interface]
pub struct A {
    #[expose(name = "a")]
    #[expose(name = "b")]
    a: u8,
    #[exclude]
    #[default]
    #[exclude]
    b: u8,
}

/// Never runs.
fn main() {}

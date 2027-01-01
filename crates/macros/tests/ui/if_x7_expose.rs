//! IF-X7: `#[expose]` without a name, and with something else.

use pravel::prelude::*;

/// Data.
#[interface]
pub struct A {
    #[expose]
    a: u8,
    #[expose("b")]
    b: u8,
    #[expose(name = c)]
    c: u8,
    #[expose(rename = "d")]
    d: u8,
}

/// Data in cases.
#[interface]
pub enum B {
    #[expose]
    A,
}

/// Never runs.
fn main() {}

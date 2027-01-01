//! IF-X8: arguments for attributes that take none, and none for one that needs them.

use pravel::prelude::*;

/// Data.
#[interface]
pub struct Inner {
    x: u8,
}

/// Data around it.
#[interface]
pub struct A {
    #[exclude(always)]
    a: u8,
    #[flatten(true)]
    b: Inner,
    #[default()]
    c: u8,
    #[default = 1]
    d: u8,
}

/// Never runs.
fn main() {}

//! IF-X10: the attributes inside `#[cfg_attr]`, also in one that holds another, and on a variant.

use pravel::prelude::*;

/// Data.
#[interface]
pub struct A {
    #[cfg_attr(all(), exclude, allow(dead_code))]
    a: u8,
    #[cfg_attr(all(), cfg_attr(all(), default(1)))]
    b: u8,
}

/// Data in cases.
#[interface]
pub enum B {
    #[cfg_attr(all(), expose(name = "a"))]
    A,
}

/// Never runs.
fn main() {}

//! IF-X4: two cases.

use pravel::prelude::*;

/// Data.
#[interface(camel_case, lowercase)]
pub struct A {
    a: u8,
}

/// Never runs.
fn main() {}

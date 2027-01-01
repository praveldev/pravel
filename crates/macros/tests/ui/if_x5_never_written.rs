//! IF-X5: `#[exclude]` on a type that is only read.

use pravel::prelude::*;

/// Data.
#[interface(request)]
pub struct A {
    #[exclude]
    a: u8,
}

/// Never runs.
fn main() {}

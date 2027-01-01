//! IF-X9: `forbid_non_whitelisted` with `#[flatten]`.

use pravel::prelude::*;

/// Data.
#[interface]
pub struct Inner {
    x: u8,
}

/// Data around it.
#[interface(forbid_non_whitelisted)]
pub struct A {
    #[flatten]
    inner: Inner,
}

/// Never runs.
fn main() {}

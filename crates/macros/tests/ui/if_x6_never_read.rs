//! IF-X6: `#[default]` and `forbid_non_whitelisted` on a type that is only written.

use pravel::prelude::*;

/// Data.
#[interface(response, forbid_non_whitelisted)]
pub struct A {
    #[default]
    a: u8,
    #[default(1)]
    b: u8,
}

/// Never runs.
fn main() {}

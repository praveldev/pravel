//! IF-X2: `#[interface]` on what is no data.

use pravel::prelude::*;

/// Function.
#[interface]
pub fn now() -> u64 {
    0
}

/// Untagged data.
#[interface]
pub union Bits {
    int: u32,
    float: f32,
}

/// Never runs.
fn main() {}

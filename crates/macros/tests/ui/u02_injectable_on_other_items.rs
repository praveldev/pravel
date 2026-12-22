//! U2: `#[injectable]` on a function, an enum and a union.

use pravel::prelude::*;

/// Not a class.
#[injectable]
fn connect() {}

/// Has no fields of its own.
#[injectable]
enum Kind {
    Small,
}

/// Has only one of its fields.
#[injectable]
union Bits {
    whole: u32,
    parts: [u8; 4],
}

/// Never runs.
fn main() {}

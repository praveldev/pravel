//! U7: `#[module]` on an enum, a tuple struct with and without a type parameter, and an `impl` block.

use pravel::prelude::*;

/// Not a struct.
#[module()]
enum A {
    Small,
}

/// Fields without names.
#[module()]
struct B(u8);

/// Fields without names, of a type parameter.
#[module()]
struct C<T: 'static>(T);

/// Module.
struct D;

#[module()]
impl D {}

/// Never runs.
fn main() {}

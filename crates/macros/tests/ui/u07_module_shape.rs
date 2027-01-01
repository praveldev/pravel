//! U7: `#[module]` on an enum, a tuple struct with and without a type parameter, and the implementation of a trait.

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
impl Unpin for D {}

/// Never runs.
fn main() {}

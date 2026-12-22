//! U29: arguments that cannot be read.

use pravel::prelude::*;

/// The path is not an expression.
struct Cats;

#[controller(path = )]
impl Cats {}

/// Every attribute has too many or too few arguments.
struct Dogs;

#[controller]
impl Dogs {
    /// Has two paths.
    #[get("a", "b")]
    fn two_paths(&self) {}

    /// Has no source.
    #[get("c")]
    fn no_source(&self, #[custom] _user: u8) {}

    /// Has no value.
    #[get("d")]
    #[set_metadata(ROLES)]
    fn no_value(&self) {}
}

/// Never runs.
fn main() {}

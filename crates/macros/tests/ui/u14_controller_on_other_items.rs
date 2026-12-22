//! U14: `#[controller]` on a struct and on a trait impl.

use pravel::prelude::*;

/// Marked on the struct, as in NestJS.
#[controller("cats")]
struct Cats;

/// Controller.
struct Dogs;

#[controller("dogs")]
impl Default for Dogs {
    /// Creates the controller.
    fn default() -> Self {
        Self
    }
}

/// Never runs.
fn main() {}

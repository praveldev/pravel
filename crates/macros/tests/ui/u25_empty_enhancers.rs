//! U25: `use_*` without arguments.

use pravel::prelude::*;

/// Controller with one route.
struct Cats;

#[controller]
#[use_guards]
#[use_filters()]
impl Cats {
    /// Lists nothing either.
    #[get]
    #[use_interceptors()]
    #[use_pipes]
    fn index(&self) {}
}

/// Never runs.
fn main() {}

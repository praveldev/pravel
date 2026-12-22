//! U24: attributes that take no arguments.

use pravel::prelude::*;

/// Provider with arguments on its attribute.
#[injectable(scope = "request")]
struct Clock;

/// Controller with one route.
struct Cats;

#[controller]
impl Cats {
    /// Has arguments on `#[context]`.
    #[get]
    fn index(&self, #[context("user")] _ctx: ExecutionContext) {}
}

/// Never runs.
fn main() {}

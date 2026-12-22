//! PI-X5: the context without its attribute.

#![allow(unused_variables)]

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Forgets `#[context]`.
    #[get]
    fn index(&self, ctx: ExecutionContext) {}
}

/// Never runs.
fn main() {}

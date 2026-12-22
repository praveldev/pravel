//! U22: 9 parameters, and 17 enhancer classes.

use pravel::prelude::*;

/// Guard class with a number, to have many of them.
struct Numbered<const N: u8>;

#[injectable]
impl<const N: u8> Numbered<N> {
    /// Creates the guard.
    fn new() -> Self {
        Self
    }
}

impl<const N: u8> CanActivate for Numbered<N> {
    /// Allows the request.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Controller without fields.
struct Cats;

#[controller]
#[rustfmt::skip]
#[use_guards(
    Numbered<1>, Numbered<2>, Numbered<3>, Numbered<4>, Numbered<5>, Numbered<6>, Numbered<7>, Numbered<8>,
    Numbered<9>, Numbered<10>, Numbered<11>, Numbered<12>, Numbered<13>, Numbered<14>, Numbered<15>, Numbered<16>,
    Numbered<17>,
)]
impl Cats {
    /// Has one parameter too many.
    #[get]
    fn all(
        &self,
        #[query("a")] a: u8,
        #[query("b")] b: u8,
        #[query("c")] c: u8,
        #[query("d")] d: u8,
        #[query("e")] e: u8,
        #[query("f")] f: u8,
        #[query("g")] g: u8,
        #[query("h")] h: u8,
        #[query("i")] i: u8,
    ) -> u8 {
        a + b + c + d + e + f + g + h + i
    }
}

/// Never runs.
fn main() {}

//! G1-d: 17 enhancer classes cause one error, and none in the module that lists the controller.

use pravel::prelude::*;

/// Guard with a number, to have many classes.
#[injectable]
struct Limit<const N: usize>;

impl<const N: usize> CanActivate for Limit<N> {
    /// Allows every call.
    async fn can_activate(&self, _ctx: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Uses too many guards.
#[injectable]
struct Cats;

#[controller]
#[use_guards(Limit<1>, Limit<2>, Limit<3>, Limit<4>, Limit<5>, Limit<6>, Limit<7>, Limit<8>, Limit<9>)]
impl Cats {
    /// Uses the others.
    #[get]
    #[use_guards(Limit<10>, Limit<11>, Limit<12>, Limit<13>, Limit<14>, Limit<15>, Limit<16>, Limit<17>, Limit<18>)]
    fn index(&self) {}
}

/// Lists the controller.
#[module(controllers = [Cats])]
struct Root;

/// Never runs.
fn main() {}

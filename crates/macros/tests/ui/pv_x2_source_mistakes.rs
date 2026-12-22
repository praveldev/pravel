//! PV-R3: a source with `=`, and two sources.

use pravel::prelude::*;

#[controller]
impl CatsController {
    /// Has no parentheses.
    #[get("value")]
    fn value(#[current_user = 1] user: u8) -> u8 {
        user
    }

    /// Has two sources.
    #[get("two")]
    fn two(#[current_user] #[query] user: u8) -> u8 {
        user
    }
}

/// Never runs.
fn main() {}

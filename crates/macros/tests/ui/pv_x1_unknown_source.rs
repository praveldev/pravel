//! PV-R3: a source that does not exist, one that is no source, one with `=`, and two sources.

use pravel::prelude::*;

/// Is a source.
fn current_user() -> impl pravel::ParamSource<Output = u8> {
    pravel::custom_typed(|_| Ok(1))
}

/// Is a function, but not of a source.
fn answer() -> u8 {
    42
}

#[controller("unknown")]
impl UnknownController {
    /// Mistypes the function.
    #[get]
    fn find(#[currnt_user] user: u8) -> u8 {
        user
    }
}

#[controller("wrong")]
impl WrongController {
    /// Names a function that returns a number.
    #[get]
    fn find(#[answer] user: u8) -> u8 {
        user
    }
}

/// Never runs.
fn main() {
    let _ = current_user();
}

//! CT-X7: a constructor in a block for a path or for one type argument.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

/// Has a class.
mod cats {
    /// Declared elsewhere.
    pub struct Cats;
}

#[injectable]
impl cats::Cats {
    fn constructor(users: Users);
}

#[injectable]
impl Repository<u8> {
    fn constructor(users: Users);
}

/// Never runs.
fn main() {}

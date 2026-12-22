//! CT-X11: the attribute on the block is missing.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

impl Auth {
    fn constructor(users: Users);
}

/// Never runs.
fn main() {}

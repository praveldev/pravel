//! CT-X5: attributes on the constructor, and `#[cfg]` on a parameter.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[controller]
impl Auth {
    #[get]
    fn constructor(users: Users);
}

#[injectable]
impl Mail {
    fn constructor(#[cfg(unix)] users: Users);
}

/// Lists the class, and adds no error.
#[module(controllers = [Auth], providers = [Users, Mail])]
struct Root;

/// Never runs.
fn main() {}

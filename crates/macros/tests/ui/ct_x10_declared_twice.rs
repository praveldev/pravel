//! CT-X10: the struct is declared too, without and with `#[injectable]`.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

/// Declared by hand.
pub struct Auth;

#[injectable]
impl Auth {
    fn constructor(users: Users);
}

/// Declared by hand, with the attribute.
#[injectable]
pub struct Mail;

#[injectable]
impl Mail {
    fn constructor(users: Users);
}

/// Never runs.
fn main() {}

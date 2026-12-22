//! CT-X6: a constructor for a request-scoped class.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable(scope = REQUEST)]
impl Tenant {
    fn constructor(users: Users);
}

/// Lists the class, and adds no error.
#[module(providers = [Users, RequestProvider<Tenant>])]
struct Root;

/// Never runs.
fn main() {}

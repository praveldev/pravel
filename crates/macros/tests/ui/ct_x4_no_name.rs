//! CT-X4: dependencies without a plain name.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl Auth {
    fn constructor(_: Users, mut users: Users, good: Users);

    /// Uses the field that has a name.
    pub fn good() -> Arc<Users> {
        self.good.clone()
    }

    /// Uses the field of `mut users`.
    pub fn users() -> Arc<Users> {
        self.users.clone()
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Auth])]
struct Root;

/// Never runs.
fn main() {}

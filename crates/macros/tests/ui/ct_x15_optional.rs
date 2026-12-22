//! CT-X15: an optional dependency.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl Auth {
    fn constructor(users: Option<Users>);

    /// Uses the field.
    pub fn is_ready() -> bool {
        self.users.is_some()
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Auth])]
struct Root;

/// Never runs.
fn main() {}

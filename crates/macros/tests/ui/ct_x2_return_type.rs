//! CT-X2: a constructor that creates the class, whose struct the user has written.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

/// Written by hand.
pub struct Auth {
    users: Arc<Users>,
}

#[injectable]
impl Auth {
    fn constructor(users: Arc<Users>) -> Self {
        Self { users }
    }

    /// Uses the field.
    pub fn users() -> Arc<Users> {
        self.users.clone()
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Auth])]
struct Root;

/// Never runs.
fn main() {}

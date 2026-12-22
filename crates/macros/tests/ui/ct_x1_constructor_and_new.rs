//! CT-X1: `constructor` and `new` in one block.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl Auth {
    fn constructor(users: Users);

    /// Creates it too.
    fn new(users: Arc<Users>) -> Self {
        Self { users }
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Auth])]
struct Root;

/// Never runs.
fn main() {}

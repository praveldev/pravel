//! CT-X8: dependencies with a pointer that pravel adds itself.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

/// Trait.
pub trait Clock: Send + Sync + 'static {}

#[injectable]
impl Auth {
    fn constructor(users: &Users, shared: &Arc<Users>, clock: Box<dyn Clock>);

    /// Uses a field.
    pub fn users() -> Arc<Users> {
        self.users.clone()
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Auth])]
struct Root;

/// Never runs.
fn main() {}

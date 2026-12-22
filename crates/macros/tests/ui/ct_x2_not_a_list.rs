//! CT-X2: constructors that do more than list the dependencies.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl Body {
    fn constructor(users: Users) {
        drop(users);
    }
}

#[controller]
impl Receiver {
    fn constructor(&self, users: Users);
}

#[controller]
impl Waits {
    async fn constructor(users: Users);
}

#[injectable]
impl Generic {
    fn constructor<T>(users: Arc<Users>);
}

/// Lists the class, and adds no error.
#[module(controllers = [Receiver, Waits], providers = [Users, Body, Generic])]
struct Root;

/// Never runs.
fn main() {}

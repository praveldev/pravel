//! CT-X14: dependencies without `Arc` that the module does not provide, among them an alias of an `Arc`.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

/// Hides an `Arc`.
type Shared = Arc<Users>;

#[injectable]
impl Auth {
    fn constructor(users: Users);
}

/// Forgets the dependency.
#[module(providers = [Auth])]
struct AuthModule;

#[injectable]
impl Mail {
    fn constructor(users: Shared);
}

/// Has the dependency, but not behind two `Arc`.
#[module(providers = [Users, Mail])]
struct MailModule;

/// Never runs.
fn main() {}

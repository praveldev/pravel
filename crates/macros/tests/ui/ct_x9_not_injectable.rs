//! CT-X9: values as dependencies.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl Server {
    fn constructor(users: Users, port: u16, host: &str, name: String);

    /// Uses the values.
    pub fn next() -> u16 {
        self.port + 1
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Server])]
struct Root;

/// Never runs.
fn main() {}

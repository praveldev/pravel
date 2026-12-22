//! CT-X12: a class without a doc comment, and a dependency that nobody reads.

#![deny(missing_docs, dead_code, unused_qualifications)]

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl Auth {
    fn constructor(users: Users);
}

/// Lists the class, and adds no error.
#[module(providers = [Users, Auth])]
struct Root;

/// Never runs.
fn main() {}

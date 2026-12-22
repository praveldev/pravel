//! SF-X3: a function that does not use `self`, called as a method, and a method called as a function.

use pravel::prelude::*;

/// Dependency.
#[injectable]
impl Health {
    fn constructor(reflector: Reflector);

    /// Does not use `self`.
    pub fn health() -> bool {
        true
    }

    /// Uses `self`.
    pub fn check(depth: u8) -> bool {
        let _ = &self.reflector;
        depth > 0
    }
}

/// Calls both the wrong way.
fn call(service: &Health) -> bool {
    service.health() && Health::check(1)
}

/// Never runs.
fn main() {}

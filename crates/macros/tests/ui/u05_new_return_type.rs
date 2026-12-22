//! U5: `new` returns something else, or nothing.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider.
struct A;

#[injectable]
impl A {
    /// Returns a shared instance.
    fn new() -> Arc<Self> {
        Arc::new(Self)
    }
}

/// Provider.
struct B;

#[injectable]
impl B {
    /// Returns nothing.
    fn new() {}
}

/// Provider.
struct C;

#[injectable]
impl C {
    /// Returns a `Result` of something else.
    fn new() -> Result<Option<Self>> {
        Ok(Some(Self))
    }
}

/// Never runs.
fn main() {}

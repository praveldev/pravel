//! T16: classes that are made injectable in two places.

use pravel::prelude::*;

/// Has the attribute on the struct and on the block.
#[injectable]
struct CatsService;

#[injectable]
impl CatsService {
    /// Creates the service.
    fn new() -> Self {
        Self
    }
}

/// Has the attribute on the struct, and `new` in the block of the controller.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Creates the controller.
    fn new() -> Self {
        Self
    }
}

/// Never runs.
fn main() {}

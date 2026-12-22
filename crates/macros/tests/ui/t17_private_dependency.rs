//! T17: public classes with a private dependency. The dependencies are part of a trait implementation.

use pravel::prelude::*;

/// Private provider.
#[injectable]
struct Hidden;

/// Has it in a private field, which plain Rust accepts.
#[injectable]
pub struct Open {
    hidden: Arc<Hidden>,
}

/// Takes it in a private constructor, which plain Rust accepts too.
pub struct Built;

#[injectable]
impl Built {
    /// Creates the class.
    fn new(_hidden: Arc<Hidden>) -> Self {
        Self
    }
}

/// Never runs.
fn main() {}

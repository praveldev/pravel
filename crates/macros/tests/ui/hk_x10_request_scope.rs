//! HK-X10: a hook of a request-scoped class.

use pravel::prelude::*;

/// Class.
pub struct Tenant;

#[injectable(scope = REQUEST)]
impl Tenant {
    /// Creates the instance.
    fn new() -> Self {
        Self
    }

    /// A hook, whose other mistakes do not matter.
    pub fn on_module_init() {}
}

/// Never runs.
fn main() {}

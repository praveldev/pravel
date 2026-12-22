//! SF-X4: `self` in `new`, in a plain `impl` block and in a trait implementation, where no receiver is added.

use pravel::prelude::*;

/// Service.
struct Auth {
    count: u32,
}

#[injectable]
impl Auth {
    /// Has no instance yet.
    fn new() -> Self {
        Self { count: self.count }
    }
}

impl Auth {
    /// No macro sees this block.
    fn count() -> u32 {
        self.count
    }
}

impl OnModuleInit for Auth {
    /// Nor this one.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

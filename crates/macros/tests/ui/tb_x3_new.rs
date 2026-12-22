//! TB-X3: `new` in the implementation of a trait of pravel, without and with `constructor`.

use pravel::prelude::*;

/// Counts.
struct Counting {
    count: u32,
}

#[injectable]
impl OnModuleInit for Counting {
    /// Belongs in a block of its own.
    fn new() -> Self {
        Self { count: 0 }
    }

    /// Reads the field.
    async fn on_module_init() -> Result<()> {
        let _ = self.count;
        Ok(())
    }
}

#[injectable]
impl OnModuleInit for Both {
    fn constructor();

    /// Creates it too.
    fn new() -> Self {
        Self
    }

    /// Does nothing.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

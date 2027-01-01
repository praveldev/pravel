//! HK6: a block with a hook that reads a field declares no class.

use pravel::prelude::*;

#[injectable]
impl Database {
    /// Reads a field.
    async fn on_module_init() -> Result<()> {
        self.config.check()
    }
}

/// Never runs.
fn main() {}

//! HK-X3: parameters on hooks that take none.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    async fn on_module_init(url: String, #[context] port: u16) -> Result<()> {
        Ok(())
    }

    /// A hook.
    async fn on_module_destroy(&self, signal: Option<ShutdownSignal>) -> Result<()> {
        Ok(())
    }

}

/// Never runs.
fn main() {}

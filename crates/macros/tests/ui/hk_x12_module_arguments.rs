//! HK-X12: the lists of a module on a block.

use pravel::prelude::*;

/// Module.
#[module]
pub struct AppModule;

#[module(providers = [Database])]
impl AppModule {
    /// A hook.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

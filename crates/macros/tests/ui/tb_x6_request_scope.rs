//! TB-X6: `scope = REQUEST` on a trait implementation, with and without `constructor`.

use pravel::prelude::*;

#[injectable(scope = REQUEST)]
impl OnModuleInit for First {
    fn constructor();

    /// Does nothing.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Declared by hand.
struct Second;

#[injectable(scope = REQUEST)]
impl OnModuleInit for Second {
    /// Does nothing.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

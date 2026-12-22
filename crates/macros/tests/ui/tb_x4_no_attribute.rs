//! TB-X4: the attribute on the block is missing.

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

impl OnModuleInit for Startup {
    fn constructor(users: Users);

    /// Does nothing.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

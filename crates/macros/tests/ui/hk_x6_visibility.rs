//! HK-X6: a visibility.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    pub async fn on_module_init() -> Result<()> {
        Ok(())
    }

    /// A hook.
    pub(crate) async fn on_module_destroy() -> Result<()> {
        Ok(())
    }

}

/// Never runs.
fn main() {}

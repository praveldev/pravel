//! HK-X5: receivers that are not `&self`.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    async fn on_module_init(self) -> Result<()> {
        Ok(())
    }

    /// A hook.
    async fn on_module_destroy(&mut self) -> Result<()> {
        Ok(())
    }

    /// A hook.
    async fn on_application_shutdown(self: Arc<Self>) -> Result<()> {
        Ok(())
    }

}

/// Never runs.
fn main() {}

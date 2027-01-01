//! HK-X7: generics of the hook itself.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    async fn on_module_init<T>() -> Result<()> {
        Ok(())
    }

    /// A hook.
    async fn on_module_destroy<'a>(&'a self) -> Result<()> {
        Ok(())
    }

    /// A hook.
    async fn on_application_bootstrap() -> Result<()>
    where
        Self: Sized,
    {
        Ok(())
    }

}

/// Never runs.
fn main() {}

//! HK-X2: a hook that is not `async`. One that returns a future is right.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    fn on_module_init() -> Result<()> {
        Ok(())
    }

    /// A hook.
    fn on_module_destroy() -> impl Future<Output = Result<()>> + Send {
        std::future::ready(Ok(()))
    }

}

/// Never runs.
fn main() {}

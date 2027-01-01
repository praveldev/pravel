//! HK-X8: a hook with an attribute that calls it.

use pravel::prelude::*;

#[controller("cats")]
impl Cats {
    fn constructor();

    /// A hook.
    #[get]
    async fn on_module_init() -> Result<()> {
        Ok(())
    }

    /// A hook.
    #[event_pattern("closed")]
    async fn on_module_destroy() -> Result<()> {
        Ok(())
    }

    /// Not a hook.
    #[get]
    async fn find() -> u8 {
        1
    }

}

/// Class.
#[injectable]
impl Jobs {
    fn constructor();

    /// A hook.
    #[cron("0 0 3 * * *")]
    async fn on_module_init() -> Result<()> {
        Ok(())
    }

}

/// Never runs.
fn main() {}

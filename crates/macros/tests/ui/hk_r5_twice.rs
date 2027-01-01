//! HK5, HK10: a hook in the class and in a separate block (E0119).

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }

}

#[injectable]
impl OnModuleInit for Database {
    /// The same hook.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

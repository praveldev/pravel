//! HK6: a block with a hook does not ask for an injectable class, since `use_factory` can create it. A module that lists
//! the class without a way to create it does.

use pravel::prelude::*;

/// Is created by nobody.
pub struct Pool {
    size: u8,
}

#[injectable]
impl Pool {
    /// Closes the pool.
    async fn on_application_shutdown() -> Result<()> {
        drop(self.size);
        Ok(())
    }
}

/// Has the hook in the separate form.
pub struct Cache(u8);

#[injectable]
impl OnModuleInit for Cache {
    /// Fills it.
    async fn on_module_init() -> Result<()> {
        drop(self.0);
        Ok(())
    }
}

/// Lists both.
#[module(providers = [Pool, Cache])]
struct AppModule;

/// Never runs.
fn main() {}

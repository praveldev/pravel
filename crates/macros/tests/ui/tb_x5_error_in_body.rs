//! TB-X5: mistakes in the methods of a trait are reported there.

use std::rc::Rc;

use pravel::prelude::*;

/// Dependency.
#[injectable]
pub struct Users;

#[injectable]
impl CanActivate for Guard {
    fn constructor(users: Users);

    /// Returns another type.
    async fn can_activate(_ctx: &ExecutionContext) -> Result<bool> {
        let _ = &self.usres;
        Ok("yes")
    }
}

#[injectable]
impl OnModuleInit for Startup {
    fn constructor(users: Users);

    /// Holds something that is not `Send` while it waits.
    async fn on_module_init() -> Result<()> {
        let held = Rc::new(1);
        std::future::ready(()).await;
        drop(held);
        let _ = &self.users;
        Ok(())
    }
}

#[injectable]
impl OnModuleDestroy for Startup {
    /// Not a method of the trait.
    async fn on_destroy() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

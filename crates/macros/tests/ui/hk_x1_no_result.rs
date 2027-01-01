//! HK-X1: hooks that return nothing.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    async fn on_module_init() {
        
    }

    /// A hook.
    fn on_application_bootstrap() -> () {
        
    }

    /// A hook.
    async fn on_module_destroy() {
        
    }

    /// A hook.
    async fn on_application_shutdown() {
        
    }

}

/// Never runs.
fn main() {}

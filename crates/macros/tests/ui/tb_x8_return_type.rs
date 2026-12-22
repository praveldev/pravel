//! TB-X8: a constructor that creates the class, in a trait implementation.

use pravel::prelude::*;

/// Written by hand, with the attribute.
#[injectable]
struct Startup;

#[injectable]
impl OnModuleInit for Startup {
    fn constructor() -> Self {
        Self
    }

    /// Does nothing.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Startup])]
struct Root;

/// Never runs.
fn main() {}

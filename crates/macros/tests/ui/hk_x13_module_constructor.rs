//! HK-X13: a module that creates itself.

use pravel::prelude::*;

/// Module.
#[module]
pub struct AppModule;

#[module]
impl AppModule {
    fn constructor(database: Database);

    /// Creates the module.
    fn new() -> Self {
        Self
    }
}

/// Never runs.
fn main() {}

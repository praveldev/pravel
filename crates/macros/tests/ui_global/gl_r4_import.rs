//! GL4: a module imports a type that is global too.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// Global module.
#[global]
#[module(providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Uses it.
#[injectable]
pub struct Users {
    #[allow(dead_code)]
    database: Arc<Database>,
}

/// Another module with the same provider. By hand, because the export of one with the macro has two sources too.
pub struct OtherModule(Arc<Database>);

impl Module for OtherModule {
    type Imports = ();

    /// Creates the provider. Never fails.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(Arc::new(Database)))
    }
}

impl Export<Database> for OtherModule {
    /// Returns the shared `Database`.
    fn export(&self) -> Arc<Database> {
        self.0.clone()
    }
}

/// Has two sources.
#[module(imports = [OtherModule], providers = [Users])]
pub struct UsersModule;

/// Never runs.
fn main() {}

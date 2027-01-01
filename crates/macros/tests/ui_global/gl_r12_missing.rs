//! GL12: with the feature, a type that the only import does not export is a missing provider.

use pravel::prelude::*;

/// Provider that stays private.
#[injectable]
pub struct Database;

/// Does not export it.
#[module(providers = [Database])]
pub struct DatabaseModule;

/// Uses it.
#[injectable]
pub struct Users {
    #[allow(dead_code)]
    database: Arc<Database>,
}

/// A controller that uses it.
#[controller("cats")]
impl Cats {
    fn constructor(database: Database);

    /// Reads the field.
    #[get]
    async fn find() -> usize {
        Arc::strong_count(&self.database)
    }
}

/// Module of the users.
#[module(imports = [DatabaseModule], providers = [Users], controllers = [Cats])]
pub struct UsersModule;

/// Never runs.
fn main() {}

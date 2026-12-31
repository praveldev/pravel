//! The connection to the database (`TypeOrmModule.forRoot`).

use pravel::prelude::*;
use pravel_orm::OrmOptions;

use crate::migrations::Migrator;

/// Names the database.
pub struct MainDb;

impl ModuleOptions for MainDb {
    type Options = OrmOptions;
    type Imports = ();

    /// Uses `SQLITE_URL`, or SQLite in memory, and runs the new migrations at the start. Never fails here: a bad URL
    /// fails the start.
    async fn create((): ()) -> Result<OrmOptions> {
        let url = std::env::var("SQLITE_URL").unwrap_or_else(|_| "sqlite::memory:".to_owned());
        Ok(OrmOptions::new(url)
            .migrations::<Migrator>()
            .entities(|list| list.register(crate::users::user_entity::User)))
    }
}

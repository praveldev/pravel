//! The connection settings (`TypeOrmModule.forRoot`).

use pravel::prelude::*;
use pravel_orm::OrmOptions;
use sea_orm::ConnectionTrait;

/// Names the database.
pub struct MainDb;

impl ModuleOptions for MainDb {
    type Options = OrmOptions;
    type Imports = ();

    /// Uses `SQLITE_URL`, or SQLite in memory, and creates the table. Never fails here: a bad URL fails the start.
    async fn create((): ()) -> Result<OrmOptions> {
        let url = std::env::var("SQLITE_URL").unwrap_or_else(|_| "sqlite::memory:".to_owned());
        Ok(OrmOptions::new(url).migrations_run(|db| async move {
            db.execute_unprepared(
                "CREATE TABLE IF NOT EXISTS users \
                 (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL UNIQUE)",
            )
            .await?;
            Ok(())
        }))
    }
}

//! Written by `pravel migration:generate` for SQLite. Read it before it runs. Do not change it after it has run
//! somewhere: write a new migration.
//!
//! Not written, decide yourself:
//! - `a.b`: another type

use pravel_orm::migrations::*;

/// Changes the database.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    /// Makes the change. Fails when the database does.
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        run_sql(
            manager,
            DbBackend::Sqlite,
            &[r##"CREATE TABLE "a" ("#" int)"##],
        )
        .await
    }

    /// Takes the change back. Fails when the database does.
    ///
    /// `down` deletes the data
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        run_sql(manager, DbBackend::Sqlite, &[r#"DROP TABLE "a""#]).await
    }
}

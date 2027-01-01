//! Written by `pravel migration:generate` for SQLite. Read it before it runs. Do not change it after it has run
//! somewhere: write a new migration.

use pravel_orm::migrations::*;

/// Renames `name` to `full_name`, and adds `active` with its index.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    /// Makes the change. Fails when the database does.
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        run_sql(
            manager,
            DbBackend::Sqlite,
            &[
                r#"ALTER TABLE "users" RENAME COLUMN "name" TO "full_name""#,
                r#"ALTER TABLE "users" ADD COLUMN "active" boolean NOT NULL DEFAULT TRUE"#,
                r#"CREATE INDEX "idx-users-active" ON "users" ("active")"#,
            ],
        )
        .await
    }

    /// Takes the change back, which deletes the values of `active`. Fails when the database does.
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        run_sql(
            manager,
            DbBackend::Sqlite,
            &[
                r#"DROP INDEX "idx-users-active""#,
                r#"ALTER TABLE "users" DROP COLUMN "active""#,
                r#"ALTER TABLE "users" RENAME COLUMN "full_name" TO "name""#,
            ],
        )
        .await
    }
}

//! Creates the table `users`. Do not change it after it has run somewhere: write a new migration.

use pravel_orm::migrations::*;

/// Creates the table `users`.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    /// Creates the table, unless a database of an earlier version of this sample has it. Fails when the database does.
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table
            .table("users")
            .if_not_exists()
            .col(big_pk_auto("id"))
            .col(string("name"))
            .col(string_uniq("email"));
        manager.create_table(table).await
    }

    /// Drops the table with its rows. Fails when the database does.
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("users").to_owned())
            .await
    }
}

//! Creates the table `products`. Do not change it after it has run somewhere: write a new migration.

use pravel_orm::migrations::*;

/// Creates the table `products`.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    /// Creates the table. Fails when the database does.
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table
            .table("products")
            .col(big_pk_auto("id"))
            .col(string_uniq("name"))
            .col(big_integer("price"))
            .col(big_integer("stock"));
        manager.create_table(table).await
    }

    /// Drops the table with its rows. Fails when the database does.
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("products").to_owned())
            .await
    }
}

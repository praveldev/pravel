//! Describe the change here. Do not change it after it has run somewhere: write a new migration.

use pravel_orm::migrations::*;

/// Changes the database.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    /// Makes the change. Fails when the database does.
    async fn up(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // manager.get_connection().execute_unprepared("UPDATE products SET stock = 0").await?;
        Ok(())
    }

    /// Takes the change back. Fails when the database does.
    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

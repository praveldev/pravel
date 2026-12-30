//! The migrations of the database.

pub mod m20261230_101500_create_products;

use pravel_orm::migrations::*;

/// Lists the migrations, the oldest first.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    /// Returns every migration of the application.
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(m20261230_101500_create_products::Migration)]
    }
}

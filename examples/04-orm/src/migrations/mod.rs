//! The migrations of the database.

pub mod m20261230_000001_create_users;
pub mod m20270101_151317_describe_columns;

use pravel_orm::migrations::*;

/// Lists the migrations, the oldest first.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    /// Returns every migration of the application.
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261230_000001_create_users::Migration),
            Box::new(m20270101_151317_describe_columns::Migration),
        ]
    }
}

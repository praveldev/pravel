//! The connection to PostgreSQL.

#[allow(clippy::module_inception)]
pub mod database;
pub mod database_module;

pub use self::{database::Database, database_module::DatabaseModule};

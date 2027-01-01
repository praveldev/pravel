//! The connection to PostgreSQL.

pub mod database_module;
pub mod main_db;

pub use self::{database_module::DatabaseModule, main_db::MainDb};

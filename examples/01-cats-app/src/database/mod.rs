//! The database and the module that owns it.

// The folder and the file have the same name.
#[allow(clippy::module_inception)]
pub mod database;
pub mod database_module;

pub use self::{
    database::{Cat, Database, DbError},
    database_module::DatabaseModule,
};

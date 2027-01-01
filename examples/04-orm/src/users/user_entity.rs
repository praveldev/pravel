//! The `users` table.

use pravel_orm::prelude::*;

/// One user, and what the routes answer.
#[entity("users")]
pub struct User {
    /// Primary key.
    #[primary_key]
    pub id: i64,
    /// Name, in the column `full_name`.
    #[column(name = "full_name", type = "varchar(80)")]
    pub name: String,
    /// Unique address.
    #[unique]
    pub email: String,
    /// Whether the user may sign in. The database fills it in for a new one.
    #[column(default = true, index)]
    pub active: bool,
}

//! The `users` table.

use pravel_orm::prelude::*;
use serde::Serialize;

/// One user, and what the routes answer.
#[entity("users")]
#[derive(Serialize)]
pub struct User {
    /// Primary key.
    #[primary_key]
    pub id: i64,
    /// Name.
    pub name: String,
    /// Unique address.
    #[unique]
    pub email: String,
}

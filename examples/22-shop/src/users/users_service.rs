//! Stores accounts.

use pravel::prelude::*;

use super::{Credentials, User};
use crate::database::Database;

/// Creates and finds accounts.
#[injectable]
impl UsersService {
    fn constructor(database: Database);

    /// Stores an account with the role `customer`. Fails with the error of the database when the email is taken.
    pub async fn create(email: &str, password_hash: &str) -> Result<User> {
        let sql =
            "INSERT INTO users (email, password_hash) VALUES ($1, $2) RETURNING id, email, role";
        let insert = sqlx::query_as(sql).bind(email).bind(password_hash);
        Ok(insert.fetch_one(self.database.pool()).await?)
    }

    /// Returns what a login needs, or `None` for an unknown email. Fails when the database does.
    pub async fn find_credentials(email: &str) -> Result<Option<Credentials>> {
        let select = sqlx::query_as("SELECT id, role, password_hash FROM users WHERE email = $1");
        Ok(select
            .bind(email)
            .fetch_optional(self.database.pool())
            .await?)
    }
}

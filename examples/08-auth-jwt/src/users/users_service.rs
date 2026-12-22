//! The accounts, held in memory.

use pravel::prelude::*;
use pravel_auth::PasswordService;

/// One account.
#[derive(Clone)]
pub struct User {
    /// Id.
    pub id: i64,
    /// Login name.
    pub username: String,
    /// Argon2id hash of the password.
    pub password_hash: String,
}

/// Finds accounts.
pub struct UsersService {
    users: Vec<User>,
}

#[injectable]
impl UsersService {
    /// Creates the two accounts of the NestJS sample, with hashed passwords. Fails when hashing fails.
    pub async fn new(passwords: Arc<PasswordService>) -> Result<Self> {
        let mut users = Vec::new();
        for (id, username, password) in [(1, "john", "changeme"), (2, "maria", "guess")] {
            users.push(User {
                id,
                username: username.to_owned(),
                password_hash: passwords.hash(password.to_owned()).await?,
            });
        }
        Ok(Self { users })
    }

    /// Returns the account with this name.
    pub fn find_one(&self, username: &str) -> Option<User> {
        self.users
            .iter()
            .find(|user| user.username == username)
            .cloned()
    }
}

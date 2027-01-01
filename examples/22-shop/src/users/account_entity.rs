//! The table `users`.

use std::fmt;

use pravel_orm::prelude::*;

use super::Role;

/// The Argon2id hash with its salt and parameters. `Debug` writes `***`, so that it cannot get into a log.
#[derive(Clone, PartialEq, Eq, DeriveValueType)]
pub struct PasswordHash(pub String);

impl fmt::Debug for PasswordHash {
    /// Writes `***`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// A row of `users`. Answers show a [`User`](super::User). `PasswordHash` cannot be written as JSON, so the build
/// fails without the `#[exclude]`.
#[entity("users")]
pub struct Account {
    /// Primary key.
    #[primary_key]
    pub id: i64,
    /// Unique, in lower case.
    #[unique]
    pub email: String,
    /// The hash of the password.
    #[exclude]
    pub password_hash: PasswordHash,
    /// What the account may do.
    #[column(default = "customer")]
    pub role: Role,
}

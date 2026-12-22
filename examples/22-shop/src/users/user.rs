//! An account.

use pravel_openapi::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Type};

/// What an account may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Role {
    /// Places orders.
    Customer,
    /// Also adds products.
    Admin,
}

/// An account, as answers show it. It has no field for the password hash.
#[derive(Debug, Clone, Serialize, JsonSchema, FromRow)]
pub struct User {
    /// Primary key.
    pub id: i64,
    /// Unique, in lower case.
    pub email: String,
    /// What the account may do.
    pub role: Role,
}

/// What a login needs. Not `Serialize` and not `Debug`, so that the hash cannot leave by accident.
#[derive(FromRow)]
pub struct Credentials {
    /// Id of the account.
    pub id: i64,
    /// Role of the account.
    pub role: Role,
    /// The Argon2id hash with its salt and parameters.
    pub password_hash: String,
}

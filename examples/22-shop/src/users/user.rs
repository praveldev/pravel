//! What an account looks like from outside.

use pravel_orm::prelude::*;
use pravel_validation::dto;

use super::Account;

/// What an account may do.
#[dto(request, response)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[serde(rename_all = "lowercase")]
#[sea_orm(rs_type = "String", db_type = "Text")]
pub enum Role {
    /// Places orders.
    #[sea_orm(string_value = "customer")]
    Customer,
    /// Also adds products.
    #[sea_orm(string_value = "admin")]
    Admin,
}

/// An account, as answers show it. It has no field for the password hash.
#[dto(response)]
#[derive(Debug, Clone)]
pub struct User {
    /// Primary key.
    pub id: i64,
    /// Unique, in lower case.
    pub email: String,
    /// What the account may do.
    pub role: Role,
}

impl From<Account> for User {
    /// Leaves the password hash behind.
    fn from(account: Account) -> Self {
        Self {
            id: account.id,
            email: account.email,
            role: account.role,
        }
    }
}

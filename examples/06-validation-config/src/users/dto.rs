//! The body of `POST /users`, with its rules (`class-validator`).

use pravel_validation::Validate;
use serde::Deserialize;

/// A new user. A handler parameter of this type is validated before the handler runs.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateUserDto {
    /// Not empty.
    #[is_not_empty]
    pub name: String,
    /// An email address.
    #[is_email]
    pub email: String,
    /// At least 18.
    #[min(18)]
    pub age: u32,
}

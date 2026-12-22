//! Bodies of the users routes.

use serde::Deserialize;

/// Body of `POST /users`.
#[derive(Deserialize)]
pub struct CreateUserDto {
    /// Name.
    pub name: String,
    /// Address.
    pub email: String,
}

/// Body of `PATCH /users/:id`.
#[derive(Deserialize)]
pub struct UpdateUserDto {
    /// New name.
    pub name: String,
}

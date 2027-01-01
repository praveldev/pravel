//! Bodies of the users routes, with their rules.

use pravel_orm::prelude::*;
use pravel_validation::dto;

use super::user_entity::user;

/// Body of `POST /users`.
#[dto]
#[derive(DeriveIntoActiveModel)]
#[sea_orm(active_model = "user::ActiveModel")]
pub struct CreateUserDto {
    /// Name, not empty and as long as the column takes.
    #[is_not_empty]
    #[max_length(80)]
    pub name: String,
    /// An email address.
    #[is_email]
    pub email: String,
}

/// Body of `PATCH /users/:id`.
#[dto]
#[derive(DeriveIntoActiveModel)]
#[sea_orm(active_model = "user::ActiveModel")]
pub struct UpdateUserDto {
    /// New name, not empty and as long as the column takes.
    #[is_not_empty]
    #[max_length(80)]
    pub name: String,
}

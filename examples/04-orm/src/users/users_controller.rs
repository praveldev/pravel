//! HTTP routes of the users.

use pravel::prelude::*;

use super::{
    UsersService,
    dto::{CreateUserDto, UpdateUserDto},
    user_entity::Model,
};

/// Serves `/users`.
#[controller("users")]
impl UsersController {
    fn constructor(users: UsersService);

    /// Creates a user.
    #[post]
    pub async fn create(dto: CreateUserDto) -> Result<Model> {
        self.users.create(dto).await
    }

    /// Lists the users.
    #[get]
    pub async fn find_all() -> Result<Vec<Model>> {
        self.users.find_all().await
    }

    /// Returns one user.
    #[get(":id")]
    pub async fn find_one(id: i64) -> Result<Model> {
        self.users.find_one(id).await
    }

    /// Changes a user.
    #[patch(":id")]
    pub async fn update(id: i64, dto: UpdateUserDto) -> Result<Model> {
        self.users.update(id, dto).await
    }

    /// Removes a user.
    #[delete(":id")]
    #[http_code(StatusCode::NO_CONTENT)]
    pub async fn remove(id: i64) -> Result<()> {
        self.users.remove(id).await
    }
}

//! Business logic of the users.

use pravel::prelude::*;
use pravel_orm::Repository;

use super::{
    dto::{CreateUserDto, UpdateUserDto},
    user_entity::User,
};
use crate::database::MainDb;

/// Creates, reads, changes and removes users.
#[injectable]
impl UsersService {
    fn constructor(users: Repository<User, MainDb>);

    /// Stores a user. Fails when the email is taken.
    pub async fn create(dto: CreateUserDto) -> Result<User> {
        self.users.insert(dto).await
    }

    /// Returns every user.
    pub async fn find_all() -> Result<Vec<User>> {
        self.users.find_all().await
    }

    /// Returns one user. Fails with 404 when there is none.
    pub async fn find_one(id: i64) -> Result<User> {
        let user = self.users.find_one_by_id(id).await?;
        user.ok_or_else(|| NotFoundException::new(format!("User {id} not found")).into())
    }

    /// Changes the name. Fails with 404 when there is no such user.
    pub async fn update(id: i64, dto: UpdateUserDto) -> Result<User> {
        self.find_one(id).await?;
        self.users.update_by_id(id, dto).await
    }

    /// Removes one user. Fails with 404 when there is no such user.
    pub async fn remove(id: i64) -> Result<()> {
        if self.users.delete_by_id(id).await? {
            Ok(())
        } else {
            Err(NotFoundException::new(format!("User {id} not found")).into())
        }
    }
}

//! Business logic of the users.

use pravel::prelude::*;
use pravel_orm::Repository;
use sea_orm::{IntoActiveModel, Set};

use super::{
    dto::{CreateUserDto, UpdateUserDto},
    user_entity::{ActiveModel, Entity, Model},
};
use crate::database::MainDb;

/// Creates, reads, changes and removes users.
#[injectable]
impl UsersService {
    fn constructor(users: Repository<Entity, MainDb>);

    /// Stores a user. Fails when the email is taken.
    pub async fn create(dto: CreateUserDto) -> Result<Model> {
        let row = ActiveModel {
            name: Set(dto.name),
            email: Set(dto.email),
            ..Default::default()
        };
        self.users.insert(row).await
    }

    /// Returns every user.
    pub async fn find_all() -> Result<Vec<Model>> {
        self.users.find().await
    }

    /// Returns one user. Fails with 404 when there is none.
    pub async fn find_one(id: i64) -> Result<Model> {
        let user = self.users.find_one_by_id(id).await?;
        user.ok_or_else(|| NotFoundException::new(format!("User {id} not found")).into())
    }

    /// Changes the name. Fails with 404 when there is no such user.
    pub async fn update(id: i64, dto: UpdateUserDto) -> Result<Model> {
        let mut row = self.find_one(id).await?.into_active_model();
        row.name = Set(dto.name);
        self.users.update(row).await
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

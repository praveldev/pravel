//! Business logic of the cats feature.

use pravel::prelude::*;

use super::dto::CreateCatDto;
use crate::database::{Cat, Database};

/// Creates and finds cats.
#[injectable]
impl CatsService {
    fn constructor(database: Database);

    /// Stores a cat. Fails with `DbError::Conflict` when the name is taken.
    pub async fn create(dto: CreateCatDto) -> Result<Cat> {
        Ok(self.database.insert_cat(dto.name, dto.age).await?)
    }

    /// Returns one cat. Fails with `NotFoundException` when the id is unknown.
    pub async fn find_one(id: i64) -> Result<Cat> {
        let cat = self.database.find_cat(id).await?;
        cat.ok_or_else(|| NotFoundException::new(format!("Cat {id} not found")).into())
    }
}

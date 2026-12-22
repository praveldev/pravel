//! HTTP routes of the cats feature.

use pravel::prelude::*;

use super::{
    CatsService,
    dto::CreateCatDto,
    guards::{RolesGuard, roles},
};
use crate::{common::TransformInterceptor, database::Cat};

/// Serves `/cats`.
#[controller("cats")]
#[use_guards(RolesGuard)]
#[use_interceptors(TransformInterceptor)]
impl CatsController {
    fn constructor(cats: CatsService);

    /// Creates a cat. Fails when the name is taken. The parameter has no attribute, so it is the body.
    #[post]
    pub async fn create(dto: CreateCatDto) -> Result<Cat> {
        self.cats.create(dto).await
    }

    /// Returns one cat. Fails with `NotFoundException` when the id is unknown. A pipe needs the explicit `#[param]`.
    #[get(":id")]
    #[apply(roles(&["reader"]))]
    pub async fn find_one(#[param("id", ParseIntPipe)] id: i64) -> Result<Cat> {
        self.cats.find_one(id).await
    }

    /// Describes one cat in a sentence: the second version of the route, at `GET /v2/cats/:id`. The parameter has no
    /// attribute, so it is the `:id` of the path. Fails with `NotFoundException` when the id is unknown.
    #[get(":id")]
    #[version("2")]
    #[apply(roles(&["reader"]))]
    pub async fn describe(id: i64) -> Result<String> {
        let cat = self.cats.find_one(id).await?;
        Ok(format!("{} is {} years old", cat.name, cat.age))
    }
}

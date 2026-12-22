//! HTTP routes of the cats.

use pravel::prelude::*;
use pravel_openapi::{api_response, api_tags};

use super::{
    CatsService,
    dto::{Cat, CreateCatDto},
};

/// Serves `/cats`.
#[controller("cats")]
#[apply(api_tags(["cats"]))]
impl CatsController {
    fn constructor(cats: CatsService);

    /// Create a cat.
    #[post]
    #[apply(api_response(StatusCode::BAD_REQUEST, "The body does not fit"))]
    pub fn create(dto: CreateCatDto) -> Cat {
        self.cats.create(dto)
    }

    /// Find one cat.
    #[get(":id")]
    #[apply(api_response(StatusCode::NOT_FOUND, "No cat has this id"))]
    pub fn find_one(id: usize) -> Result<Cat> {
        self.cats
            .find_one(id)
            .ok_or_else(|| NotFoundException::new(format!("Cat {id} not found")).into())
    }
}

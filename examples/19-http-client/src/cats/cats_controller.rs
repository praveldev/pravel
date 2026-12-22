//! The route of the application, and the stand-in for the other service.

use pravel::prelude::*;

use super::{CatsService, cats_service::Cat};

/// Serves `/cats`.
#[controller("cats")]
impl CatsController {
    fn constructor(cats: CatsService);

    /// Returns a cat that was fetched from the other service.
    #[get(":id")]
    pub async fn find_one(id: u32) -> Result<Cat> {
        self.cats.find_one(id).await
    }
}

/// Plays the other service at `/upstream`. A real application has no such controller.
#[controller("upstream/cats")]
impl UpstreamController {
    /// Returns a cat.
    #[get(":id")]
    pub fn find_one(id: u32) -> Cat {
        Cat {
            id,
            name: format!("Cat number {id}"),
        }
    }
}

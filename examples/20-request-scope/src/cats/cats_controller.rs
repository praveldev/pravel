//! HTTP routes of the cats.

use pravel::prelude::*;

use super::{CatsService, Tenant};

/// Serves `/cats`.
#[controller("cats")]
impl CatsController {
    fn constructor(cats: CatsService);

    /// Lists the cats of the caller. The handler asks for the instance of this request.
    #[get]
    pub fn find_all(#[request_scoped] tenant: Arc<Tenant>) -> String {
        self.cats.find_all(&tenant)
    }
}

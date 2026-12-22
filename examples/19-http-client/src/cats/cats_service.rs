//! Calls the cat service (`HttpService` of `@nestjs/axios`).

use std::time::Duration;

use pravel::prelude::*;
use pravel_http_client::{HttpModuleOptions, HttpService};
use serde::{Deserialize, Serialize};

/// Names the service that is called.
pub struct CatApi;

impl ModuleOptions for CatApi {
    type Options = HttpModuleOptions;
    type Imports = ();

    /// `CAT_API_URL`, or the stand-in that this application serves itself, so that nothing outside is needed.
    async fn create((): ()) -> Result<HttpModuleOptions> {
        let url = std::env::var("CAT_API_URL").unwrap_or_else(|_| {
            let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_owned());
            format!("http://127.0.0.1:{port}/upstream")
        });
        Ok(HttpModuleOptions::new()
            .base_url(url)
            .timeout(Duration::from_secs(3)))
    }
}

/// A cat of the other service.
#[derive(Serialize, Deserialize)]
pub struct Cat {
    /// Id.
    pub id: u32,
    /// Name.
    pub name: String,
}

/// Reads cats.
#[injectable]
impl CatsService {
    fn constructor(http: HttpService<CatApi>);

    /// Returns one cat. Fails when the service is down, slow or answers an error: 502 or 504.
    pub async fn find_one(id: u32) -> Result<Cat> {
        let answer = self.http.get(&format!("/cats/{id}")).send().await?;
        Ok(answer.json::<Cat>()?)
    }
}

//! A cats API with an OpenAPI document.
//!
//! The code lives in a library, so that both `main.rs` and the tests can use it.

pub mod app_module;
pub mod cats;

use app_module::AppModule;
use pravel::prelude::*;
use pravel_openapi::{DocumentBuilder, SwaggerModule};

/// Serves the Swagger UI at `/api` and the document at `/api-json` (`SwaggerModule.setup`).
pub fn setup_swagger(app: &mut App<AppModule, AxumAdapter>) {
    let config = DocumentBuilder::new()
        .set_title("Cats example")
        .set_description("The cats API description")
        .set_version("1.0")
        .add_tag("cats", "Everything about cats")
        .build();
    SwaggerModule::setup("api", app, config);
}

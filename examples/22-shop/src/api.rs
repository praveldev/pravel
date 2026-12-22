//! The description of the API (`DocumentBuilder`).

use pravel_openapi::{DocumentBuilder, DocumentConfig};

/// Describes the shop for its OpenAPI document.
pub fn document() -> DocumentConfig {
    DocumentBuilder::new()
        .set_title("Shop")
        .add_bearer_auth()
        .add_security_requirements("bearer")
        .build()
}

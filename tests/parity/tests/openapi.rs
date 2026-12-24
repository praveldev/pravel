//! `pravel-openapi` against the document of `@nestjs/swagger` for one controller.
//!
//! `@nestjs/swagger` is not installed and nothing was recorded. The expected shape is that of its documentation and
//! of section 1.1 of `docs/design/0.8-openapi.md`: `operationId` is `Controller_method`, a path parameter is
//! required, a whole body is a required `application/json` body, a `POST` answers 201. Documented differences: OpenAPI
//! 3.1 (NestJS writes 3.0), a tag without `@ApiTags` (OA-5) and the reason phrase as the description (OA-14).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use pravel::prelude::*;
use pravel_openapi::{DocumentBuilder, JsonSchema, SwaggerModule};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// A new cat.
#[derive(Deserialize, JsonSchema)]
pub struct CreateCatDto {
    /// Its name.
    pub name: String,
}

/// A cat.
#[derive(Serialize, JsonSchema)]
pub struct Cat {
    /// Its number.
    pub id: i64,
}

/// The routes.
#[controller("cats")]
impl CatsController {
    /// Adds a cat.
    #[post]
    fn create(dto: CreateCatDto) -> Cat {
        Cat {
            id: i64::from(!dto.name.is_empty()),
        }
    }

    /// Finds a cat.
    #[get(":id")]
    fn find_one(#[param("id", ParseIntPipe)] id: i64) -> Cat {
        Cat { id }
    }
}

/// The application.
#[module(controllers = [CatsController])]
struct AppModule;

/// OA-1, OA-4, OA-13, OA-14: paths, parameters, body, responses and schemas of one controller.
#[tokio::test]
async fn the_document_of_one_controller() {
    let mut app = Factory::create::<AppModule>().await.unwrap();
    app.init().await.unwrap();
    let config = DocumentBuilder::new()
        .set_title("Cats")
        .set_version("1.0")
        .build();
    let document = SwaggerModule::create_document(&app, &config).unwrap();
    let document = document.as_value();

    assert_eq!(document["openapi"], "3.1.0");
    assert_eq!(document["info"]["title"], "Cats");
    assert_eq!(document["info"]["version"], "1.0");

    let create = &document["paths"]["/cats"]["post"];
    assert_eq!(create["operationId"], "CatsController_create");
    assert_eq!(create["tags"], json!(["Cats"]));
    assert_eq!(create["requestBody"]["required"], true);
    assert_eq!(
        create["requestBody"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/CreateCatDto" })
    );
    assert_eq!(
        create["responses"]["201"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/Cat" })
    );

    let find = &document["paths"]["/cats/{id}"]["get"];
    assert_eq!(find["operationId"], "CatsController_find_one");
    let parameter = &find["parameters"][0];
    assert_eq!(
        (&parameter["name"], &parameter["in"], &parameter["required"]),
        (&json!("id"), &json!("path"), &json!(true))
    );
    assert_eq!(parameter["schema"]["type"], "integer");
    assert!(find["responses"]["200"].is_object());

    let dto = &document["components"]["schemas"]["CreateCatDto"];
    assert_eq!(dto["type"], "object");
    assert_eq!(dto["properties"]["name"]["type"], "string");
    assert_eq!(dto["required"], json!(["name"]));
}

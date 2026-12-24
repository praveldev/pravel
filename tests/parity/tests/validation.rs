//! `pravel-validation` against `class-validator` 0.15.1 behind `ValidationPipe` of NestJS.
//!
//! `class-validator` and `validator.js` are not installed and were not run: the expected texts were read from their
//! published sources on unpkg (`ValidationUtils.js`, `decorator/string/Matches.js`, `validator@13.15.15/lib/isEmail.js`).
//! The order and the paths of nested messages were read in the installed `@nestjs/common` 12.7.4
//! (`benches/nestjs/nest/node_modules/@nestjs/common/pipes/validation.pipe.js`, `mapChildrenToValidationErrors`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pravel::{Value, prelude::*};
use pravel_parity::*;
use pravel_validation::Validate;
use serde::Deserialize;
use serde_json::json;

/// Returns whether a nickname starts with `x`. Breaks on a missing one, so it shows whether it was asked.
fn starts_with_x(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|text| text.starts_with('x'))
}

/// One line of an order.
#[derive(Deserialize, Validate)]
struct Item {
    #[min(1)]
    quantity: i64,
}

/// A body with one rule of each kind that is compared.
#[derive(Deserialize, Validate)]
struct Dto {
    #[matches("^[A-Z]{2}$")]
    country: Option<String>,
    #[matches("^a/b$")]
    path: Option<String>,
    #[is_in(["red", "green"])]
    colour: Option<String>,
    #[is_email]
    email: Option<String>,
    #[validate_by(starts_with_x, "nickname must start with x")]
    nickname: Option<String>,
    #[max_length(3, each)]
    tags: Option<Vec<String>>,
    #[array_max_size(1)]
    items: Option<Vec<Item>>,
    #[min_length(3)]
    #[is_email]
    last: Option<String>,
}

/// Takes the bodies.
#[controller("dto")]
impl DtoController {
    /// Answers for a valid body.
    #[post]
    fn create(_dto: Dto) -> &'static str {
        "ok"
    }
}

/// The application.
#[module(controllers = [DtoController])]
struct AppModule;

/// Posts a body and returns the status and the JSON or text of the answer. `nickname` is valid unless given, so
/// that each test sees its own rule only.
async fn post(mut body: Value, with_nickname: bool) -> (u16, Value) {
    if with_nickname {
        body["nickname"] = json!("xavier");
    }
    let router = serve::<AppModule>().await;
    let answer = call("POST", "/dto")
        .json(body.to_string())
        .send(&router)
        .await;
    let value = serde_json::from_slice(&answer.body).unwrap_or_else(|_| json!(answer.text()));
    (answer.status.as_u16(), value)
}

/// Returns the body of a refusal with these messages.
fn refusal(messages: &[&str]) -> (u16, Value) {
    let body = json!({ "statusCode": 400, "message": messages, "error": "Bad Request" });
    (400, body)
}

/// VA-9: the message of `matches` shows the regular expression as JavaScript prints it, between slashes. Not
/// recorded: read from `Matches.js` and `constraintToString`.
#[tokio::test]
async fn matches_message_has_slashes() {
    assert_eq!(
        post(json!({ "country": "vn" }), true).await,
        refusal(&["country must match /^[A-Z]{2}$/ regular expression"])
    );
}

/// VA-9: a slash inside the pattern is escaped in the printed expression (`RegExp.prototype.source`). Not recorded.
#[tokio::test]
async fn matches_message_escapes_a_slash() {
    assert_eq!(
        post(json!({ "path": "x" }), true).await,
        refusal(&[r"path must match /^a\/b$/ regular expression"])
    );
}

/// VA-9: the allowed values of `is_in` are joined with a comma and a space (`constraint.join(', ')`). Not recorded.
#[tokio::test]
async fn is_in_separates_values_with_comma_and_space() {
    assert_eq!(
        post(json!({ "colour": "blue" }), true).await,
        refusal(&["colour must be one of the following values: red, green"])
    );
}

/// VA-9: an IP literal is not an email address, because `IsEmail` leaves `allow_ip_domain` off. Not recorded: read
/// from `isEmail.js`.
#[tokio::test]
async fn is_email_refuses_an_ip_literal() {
    assert_eq!(
        post(json!({ "email": "a@[192.168.0.1]" }), true).await,
        refusal(&["email must be an email"])
    );
}

/// VA-3: `IsOptional` skips every rule of a missing value, `ValidateBy` included. Not recorded.
#[tokio::test]
async fn validate_by_is_not_asked_about_a_missing_value() {
    assert_eq!(post(json!({}), false).await, (201, json!("ok")));
}

/// VA-4: `each` gives one message for all broken items, with `each value in ` in front. Not recorded.
#[tokio::test]
async fn each_gives_one_message() {
    assert_eq!(
        post(json!({ "tags": ["long one", "other", "ok"] }), true).await,
        refusal(&["each value in tags must be shorter than or equal to 3 characters"])
    );
}

/// VA-1 and VA-6: the messages of a list come before those of its items, items carry their path, and the next
/// field follows. The bottom rule of a field comes first. Order and paths as in `validation.pipe.js` of 12.7.4; the
/// order of decorators is that of TypeScript, not recorded.
#[tokio::test]
async fn nested_messages_have_paths_and_keep_the_order() {
    let body = json!({ "items": [{ "quantity": 0 }, { "quantity": 0 }], "last": "a" });
    assert_eq!(
        post(body, true).await,
        refusal(&[
            "items must contain no more than 1 elements",
            "items.0.quantity must not be less than 1",
            "items.1.quantity must not be less than 1",
            "last must be an email",
            "last must be longer than or equal to 3 characters",
        ])
    );
}

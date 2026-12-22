//! PV: sources of the application by their own name, and validation by type, compiled and run.

#![deny(warnings, missing_docs, unused_qualifications, clippy::pedantic)]
// Clippy allows `unwrap` in test functions only. The handlers are as short as a test needs.
#![allow(
    clippy::unwrap_used,
    clippy::unused_async_trait_impl,
    clippy::unused_self,
    clippy::needless_pass_by_value
)]

mod common;

use common::{get, request, send, service};
use pravel::{Validate, prelude::*};
use serde::Deserialize;
use serde_json::json;

/// Functions that return sources.
mod auth {
    use pravel::{ParamSource, custom_typed, prelude::*};

    /// Reads a header.
    pub fn claim(name: &'static str) -> impl ParamSource<Output = String> {
        custom_typed(move |ctx| {
            let request = ctx.switch_to_http()?.get_request();
            let value = request
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok());
            Ok(value
                .ok_or_else(|| UnauthorizedException::new("who?"))?
                .to_owned())
        })
    }

    /// Reads the user.
    pub fn current_user() -> impl ParamSource<Output = String> {
        claim("x-user")
    }
}

use auth::claim;

/// Reads the user.
fn current_user() -> impl ParamSource<Output = String> {
    auth::current_user()
}

/// Has a rule.
#[derive(Deserialize)]
pub struct Dto {
    n: i64,
}

impl Validate for Dto {
    /// `n` is positive.
    fn validate(&self) -> Vec<String> {
        let is_valid = self.n > 0;
        (!is_valid)
            .then(|| "n must be positive".to_owned())
            .into_iter()
            .collect()
    }
}

/// Has no rule.
#[derive(Deserialize)]
struct Plain {
    n: i64,
}

/// Takes the number and forgets the rule.
#[injectable]
impl PipeTransform<Value> for LoosePipe {
    type Output = Dto;

    async fn transform(value: Value, _metadata: &ArgumentMetadata) -> Result<Dto> {
        Ok(Dto {
            n: value.get("n").and_then(Value::as_i64).unwrap_or_default(),
        })
    }
}

/// Uses every form.
#[controller("pv")]
impl SourcesController {
    /// Takes the user and the body.
    #[post("create")]
    fn create(#[current_user] user: String, dto: Dto) -> String {
        format!("{user} {}", dto.n)
    }

    /// Takes the query.
    #[get("query")]
    fn query(filter: Dto) -> String {
        filter.n.to_string()
    }

    /// Takes a type without rules.
    #[post("plain")]
    fn plain(plain: Plain) -> String {
        plain.n.to_string()
    }

    /// Takes a claim and a path to a function.
    #[get("claims")]
    fn claims(#[claim("x-sub")] sub: String, #[auth::current_user] user: String) -> String {
        format!("{sub} {user}")
    }

    /// Runs only its own pipe.
    #[post("loose")]
    fn loose(#[body(LoosePipe {})] dto: Dto) -> String {
        dto.n.to_string()
    }

    /// Leaves the body unread.
    #[post("unused")]
    fn unused(#[allow(unused_variables)] dto: Dto) -> &'static str {
        "ok"
    }
}

/// Lists the controller.
#[module(controllers = [SourcesController])]
struct AppModule;

/// PV-R1: the functions of the application give the values.
#[tokio::test]
async fn named_sources() {
    let service = service::<AppModule>().await;
    let headers = [("x-user", "Tom"), ("x-sub", "7")];
    let answer = send(&service, request("GET", "/pv/claims", "", &headers)).await;
    assert_eq!(answer.2, "7 Tom");
    let answer = send(
        &service,
        request("POST", "/pv/create", r#"{"n":2}"#, &headers),
    )
    .await;
    assert_eq!(answer.2, "Tom 2");
    let answer = send(&service, request("POST", "/pv/create", r#"{"n":2}"#, &[])).await;
    assert_eq!(answer.0, StatusCode::UNAUTHORIZED);
}

/// PV-R7: a type with rules is validated, inferred or not, unless the attribute has a pipe.
#[tokio::test]
async fn validation_by_type() {
    let service = service::<AppModule>().await;
    let refused =
        json!({ "statusCode": 400, "message": ["n must be positive"], "error": "Bad Request" });
    for (path, status) in [
        ("create", 400),
        ("unused", 400),
        ("plain", 201),
        ("loose", 201),
    ] {
        let path = format!("/pv/{path}");
        let answer = send(
            &service,
            request("POST", &path, r#"{"n":0}"#, &[("x-user", "Tom")]),
        )
        .await;
        assert_eq!(answer.0, status, "{path}");
        if status == 400 {
            assert_eq!(serde_json::from_str::<Value>(&answer.2).unwrap(), refused);
        }
    }
    assert_eq!(
        get(&service, "/pv/query?n=0").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&service, "/pv/query?n=3").await,
        (StatusCode::OK, "3".to_owned())
    );
}

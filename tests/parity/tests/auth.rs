//! `pravel-auth` against `@nestjs/passport` (`AuthGuard`) and the `RolesGuard` pattern of the NestJS guards page.
//!
//! `@nestjs/passport` is not installed and nothing here was recorded. The 401 body is that of
//! `new UnauthorizedException()` (`@nestjs/common` 12.7.4, installed), the 403 body that of a guard that returns
//! `false` (P2). The order of guards is P1.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use axum::Router;
use pravel::{ModuleOptions, prelude::*};
use pravel_auth::{AuthGuard, Strategy, UserRole, current_user, public, roles};
use pravel_parity::*;
use pravel_throttler::{Throttler, ThrottlerGuard, ThrottlerModule, ThrottlerOptions};
use serde_json::json;

/// The caller.
#[derive(Clone)]
struct User(String);

/// The one role.
#[derive(Clone)]
struct Admin;

impl UserRole for Admin {
    type User = User;

    /// Tells whether the caller is `root`.
    fn is_held_by(&self, user: &User) -> bool {
        record("role check");
        user.0 == "root"
    }
}

/// Takes the name of the caller from a header.
struct ByHeader;

#[injectable]
impl ByHeader {
    /// Creates the strategy.
    fn new() -> Self {
        Self
    }
}

impl Strategy for ByHeader {
    type User = User;

    /// Records `authenticate` and returns the caller of `x-user`, if there is one.
    async fn authenticate(&self, ctx: &ExecutionContext) -> Result<Option<User>> {
        record("authenticate");
        let http = ctx.switch_to_http()?;
        let value = http.get_request().headers().get("x-user");
        Ok(value
            .and_then(|value| value.to_str().ok())
            .map(|name| User(name.to_owned())))
    }
}

/// Two requests in a minute. `skip_if` records when the guard looks at a request.
struct Limits;

impl ModuleOptions for Limits {
    type Options = ThrottlerOptions;
    type Imports = ();

    /// Returns the limit.
    async fn create((): ()) -> Result<ThrottlerOptions> {
        let limit = Throttler::new(2, Duration::from_secs(60));
        Ok(ThrottlerOptions::new([limit]).skip_if(|_| {
            record("throttle");
            false
        }))
    }
}

/// The routes.
#[controller("")]
impl Api {
    /// Needs a caller.
    #[get("me")]
    fn me(#[current_user] user: User) -> String {
        record("handler");
        user.0
    }

    /// Needs no caller.
    #[get("open")]
    #[apply(public())]
    fn open() -> &'static str {
        record("handler");
        "open"
    }

    /// Needs the role.
    #[get("admin")]
    #[apply(roles(&[Admin]))]
    fn admin() -> &'static str {
        record("handler");
        "admin"
    }
}

/// The throttler is the first global guard.
#[module(
    imports = [ThrottlerModule<Limits>],
    controllers = [Api],
    providers = [
        ByHeader,
        { provide: APP_GUARD, use_class: ThrottlerGuard<Limits> },
        { provide: APP_GUARD, use_class: AuthGuard<ByHeader> },
    ],
)]
struct ThrottleFirst;

/// The authentication is the first global guard.
#[module(
    imports = [ThrottlerModule<Limits>],
    controllers = [Api],
    providers = [
        ByHeader,
        { provide: APP_GUARD, use_class: AuthGuard<ByHeader> },
        { provide: APP_GUARD, use_class: ThrottlerGuard<Limits> },
    ],
)]
struct AuthFirst;

/// Sends `GET path` as `user`, and returns the answer with the steps it took.
async fn get(router: &Router, path: &str, user: Option<&str>) -> (Answer, Vec<String>) {
    let request = call("GET", path);
    let request = match user {
        Some(user) => request.header("x-user", user),
        None => request,
    };
    let answer = request.send(router).await;
    (answer, take_journal())
}

/// AU-10: without a caller the answer is the 401 of `UnauthorizedException`, and the handler does not run.
#[tokio::test]
async fn an_unknown_caller_gets_401() {
    let router = serve::<AuthFirst>().await;
    let (answer, steps) = get(&router, "/me", None).await;
    assert_eq!(
        answer.json(),
        (401, json!({ "statusCode": 401, "message": "Unauthorized" }))
    );
    assert_eq!(steps, ["authenticate"]);
}

/// AU-11: a public route does not run the strategy.
#[tokio::test]
async fn a_public_route_skips_the_strategy() {
    let router = serve::<AuthFirst>().await;
    let (answer, steps) = get(&router, "/open", None).await;
    assert_eq!(answer.plain(), (200, "open"));
    assert_eq!(steps, ["throttle", "handler"]);
}

/// AU-22 and P2: a caller without the role gets the 403 of a guard that returns `false`. The global guard runs
/// before the guard of the method (P1).
#[tokio::test]
async fn a_caller_without_the_role_gets_403() {
    let router = serve::<AuthFirst>().await;
    let (answer, steps) = get(&router, "/admin", Some("ann")).await;
    assert_eq!(
        answer.json(),
        (
            403,
            json!({ "statusCode": 403, "message": "Forbidden resource", "error": "Forbidden" })
        )
    );
    assert_eq!(steps, ["authenticate", "throttle", "role check"]);
}

/// P1: a throttler declared first counts callers that the authentication refuses, and then refuses them itself.
#[tokio::test]
async fn throttler_first_counts_refused_callers() {
    let router = serve::<ThrottleFirst>().await;
    for _ in 0..2 {
        let (answer, steps) = get(&router, "/me", None).await;
        assert_eq!(answer.status.as_u16(), 401);
        assert_eq!(steps, ["throttle", "authenticate"]);
    }
    let (answer, steps) = get(&router, "/me", None).await;
    assert_eq!(answer.status.as_u16(), 429);
    assert_eq!(steps, ["throttle"]);
}

/// P1: an authentication declared first refuses before anything is counted.
#[tokio::test]
async fn auth_first_refuses_before_counting() {
    let router = serve::<AuthFirst>().await;
    for _ in 0..3 {
        let (answer, steps) = get(&router, "/me", None).await;
        assert_eq!(answer.status.as_u16(), 401);
        assert_eq!(steps, ["authenticate"]);
    }
    let (answer, steps) = get(&router, "/me", Some("ann")).await;
    assert_eq!(answer.plain(), (200, "ann"));
    assert_eq!(steps, ["authenticate", "throttle", "handler"]);
}

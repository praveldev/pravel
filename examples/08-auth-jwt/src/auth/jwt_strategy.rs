//! The keys of the tokens, and who the caller of a request is.

use pravel::prelude::*;
use pravel_auth::{JwtOptions, JwtService, Strategy};
use pravel_validation::dto;
use serde::{Deserialize, Serialize};

/// Names the `JwtModule.register` of the sample.
pub struct Jwt;

impl ModuleOptions for Jwt {
    type Options = JwtOptions;
    type Imports = ();

    /// Signs with HS256 and `JWT_SECRET`. The fallback is for this sample only: never ship a known secret.
    async fn create((): ()) -> Result<JwtOptions> {
        let secret = std::env::var("JWT_SECRET")
            .unwrap_or_else(|_| "only-for-this-sample-never-for-production".to_owned());
        Ok(JwtOptions::secret(secret))
    }
}

/// The content of a token, without `exp`, which `JwtService` writes.
#[derive(Serialize, Deserialize)]
pub struct Claims {
    /// Id of the user, as text.
    pub sub: String,
    /// Login name.
    pub username: String,
}

/// The caller, as verified from the token.
#[dto(response)]
#[derive(Clone)]
pub struct AuthUser {
    /// Id of the account.
    pub sub: String,
    /// Login name.
    pub username: String,
}

/// Reads the caller from the bearer token. The global `AuthGuard` runs it.
#[injectable]
impl Strategy for JwtStrategy {
    fn constructor(jwt: JwtService<Jwt>);

    type User = AuthUser;

    /// Returns the caller, or `None`, which is a 401. Never fails.
    async fn authenticate(ctx: &ExecutionContext) -> Result<Option<AuthUser>> {
        let claims = self.jwt.verify_bearer::<Claims>(ctx);
        Ok(claims.map(|claims| AuthUser {
            sub: claims.sub,
            username: claims.username,
        }))
    }
}

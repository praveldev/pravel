//! Routes of the authentication.

use pravel::prelude::*;
use pravel_auth::{current_user, public};
use serde::Deserialize;

use super::{AuthService, AuthUser, auth_service::AccessToken};

/// Body of `POST /auth/login`.
#[derive(Deserialize)]
pub struct SignInDto {
    /// Login name.
    pub username: String,
    /// Password.
    pub password: String,
}

/// Serves `/auth`.
#[controller("auth")]
impl AuthController {
    fn constructor(auth: AuthService);

    /// Answers a token. It is the only route that needs none (`@Public()`).
    #[post("login")]
    #[http_code(StatusCode::OK)]
    #[apply(public())]
    pub async fn sign_in(dto: SignInDto) -> Result<AccessToken> {
        self.auth.sign_in(&dto.username, dto.password).await
    }

    /// Returns the caller of the token.
    #[get("profile")]
    pub fn profile(#[current_user] user: AuthUser) -> AuthUser {
        user
    }
}

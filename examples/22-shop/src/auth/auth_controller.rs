//! The routes for registration and login.

use pravel::prelude::*;
use pravel_auth::public;
use pravel_throttler::ThrottlerGuard;

use super::{AccessToken, AuthService, auth_module::LoginLimit, dto::CredentialsDto};
use crate::users::User;

/// Serves `/auth`, open to everyone and limited for each address.
#[controller("auth")]
#[apply(public())]
#[use_guards(ThrottlerGuard<LoginLimit>)]
impl AuthController {
    fn constructor(auth: AuthService);

    /// Creates an account. Fails with 400 when a rule is broken and with 409 when the email is taken.
    #[post("register")]
    pub async fn register(dto: CredentialsDto) -> Result<User> {
        self.auth.register(dto).await
    }

    /// Answers a token. Fails with 401 when the email or the password is wrong, without saying which.
    #[post("login")]
    #[http_code(StatusCode::OK)]
    pub async fn login(dto: CredentialsDto) -> Result<AccessToken> {
        self.auth.login(dto).await
    }
}

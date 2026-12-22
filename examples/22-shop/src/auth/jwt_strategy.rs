//! The tokens, and who the caller of a request is (`@nestjs/jwt` and a `PassportStrategy`).

use pravel::prelude::*;
use pravel_auth::{JwtOptions, JwtService, Strategy, UserRole};
use serde::{Deserialize, Serialize};

use crate::{
    config::{Config, ConfigModule},
    users::Role,
};

/// Names the `JwtModule.register` of the shop. A token lives 15 minutes, the default.
pub struct Jwt;

impl ModuleOptions for Jwt {
    type Options = JwtOptions;
    type Imports = (Arc<ConfigModule>,);

    /// Signs with HS256 and the secret of the settings. Never fails.
    async fn create((config,): Self::Imports) -> Result<JwtOptions> {
        let secret = config.get::<Config>().jwt_secret.expose().clone();
        Ok(JwtOptions::secret(secret))
    }
}

/// The caller, as verified from the token.
#[derive(Debug, Clone, Copy)]
pub struct AuthUser {
    /// Id of the account.
    pub id: i64,
    /// Role at the time of the login.
    pub role: Role,
}

impl UserRole for Role {
    type User = AuthUser;

    /// Compares with the role in the token.
    fn is_held_by(&self, user: &AuthUser) -> bool {
        user.role == *self
    }
}

/// The content of a token, without `exp`, which `JwtService` writes.
#[derive(Serialize, Deserialize)]
pub struct Claims {
    /// Id of the user, as text.
    pub sub: String,
    /// Role of the user.
    pub role: Role,
}

/// Reads the caller from the bearer token. The global `AuthGuard` runs it.
#[injectable]
impl Strategy for JwtStrategy {
    fn constructor(jwt: JwtService<Jwt>);

    type User = AuthUser;

    /// Returns the caller, or `None`, which is a 401. The reason is not told on purpose. Never fails.
    async fn authenticate(ctx: &ExecutionContext) -> Result<Option<AuthUser>> {
        let claims = self.jwt.verify_bearer::<Claims>(ctx);
        Ok(claims.and_then(|claims| {
            Some(AuthUser {
                id: claims.sub.parse().ok()?,
                role: claims.role,
            })
        }))
    }
}

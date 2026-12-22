//! Registration and login.

use pravel::prelude::*;
use pravel_auth::{JwtService, PasswordService};
use pravel_openapi::JsonSchema;
use serde::Serialize;

use super::{AuthUser, Claims, Jwt, dto::CredentialsDto};
use crate::users::{User, UsersService};

/// The answer to a login.
#[derive(Serialize, JsonSchema)]
pub struct AccessToken {
    /// The token, for the header `Authorization: Bearer <token>`.
    pub access_token: String,
    /// Seconds until the token expires.
    pub expires_in: u64,
}

/// Creates accounts and checks logins.
#[injectable]
impl AuthService {
    fn constructor(users: UsersService, passwords: PasswordService, jwt: JwtService<Jwt>);

    /// Stores an account. Fails with the error of the database when the email is taken.
    pub async fn register(dto: CredentialsDto) -> Result<User> {
        let email = dto.normalized_email();
        let hash = self.passwords.hash(dto.password).await?;
        self.users.create(&email, &hash).await
    }

    /// Checks the password and signs a token. An unknown email costs the same work and gives the same 401 as a wrong
    /// password, so that login does not tell which emails have an account. Registration does: it answers 409 for a
    /// taken email.
    pub async fn login(dto: CredentialsDto) -> Result<AccessToken> {
        let found = self.users.find_credentials(&dto.normalized_email()).await?;
        let (user, hash) = match found {
            Some(found) => (
                Some(AuthUser {
                    id: found.id,
                    role: found.role,
                }),
                Some(found.password_hash),
            ),
            None => (None, None),
        };
        let matches = self.passwords.verify(dto.password, hash).await?;
        match user {
            Some(user) if matches => self.token(user),
            _ => Err(UnauthorizedException::new("Invalid credentials").into()),
        }
    }

    /// Signs a token for the user. Fails when signing fails.
    pub fn token(user: AuthUser) -> Result<AccessToken> {
        let claims = Claims {
            sub: user.id.to_string(),
            role: user.role,
        };
        Ok(AccessToken {
            access_token: self.jwt.sign(&claims)?,
            expires_in: self.jwt.lifetime().as_secs(),
        })
    }
}

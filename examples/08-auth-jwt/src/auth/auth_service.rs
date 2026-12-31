//! Checks a login and signs a token.

use pravel::prelude::*;
use pravel_auth::{JwtService, PasswordService};
use pravel_validation::dto;

use super::{Claims, Jwt};
use crate::users::UsersService;

/// The answer to a login.
#[dto(response)]
pub struct AccessToken {
    /// The token, for the header `Authorization: Bearer <token>`.
    pub access_token: String,
}

/// Signs users in.
#[injectable]
impl AuthService {
    fn constructor(users: UsersService, passwords: PasswordService, jwt: JwtService<Jwt>);

    /// Returns a token. Fails with 401 for an unknown name and for a wrong password, which cost the same time.
    pub async fn sign_in(username: &str, password: String) -> Result<AccessToken> {
        let user = self.users.find_one(username);
        let hash = user.as_ref().map(|user| user.password_hash.clone());
        let matches = self.passwords.verify(password, hash).await?;
        let Some(user) = user.filter(|_| matches) else {
            return Err(UnauthorizedException::new("Unauthorized").into());
        };
        let claims = Claims {
            sub: user.id.to_string(),
            username: user.username,
        };
        Ok(AccessToken {
            access_token: self.jwt.sign(&claims)?,
        })
    }
}

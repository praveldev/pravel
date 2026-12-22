//! Module of the authentication.

use pravel::prelude::*;
use pravel_auth::{JwtModule, PasswordModule};

use super::{AuthController, AuthService, Jwt, JwtStrategy};
use crate::users::UsersModule;

/// Owns the login. It exports the strategy, which the global guard of `AppModule` needs.
#[module(
    imports = [JwtModule<Jwt>, PasswordModule, UsersModule],
    controllers = [AuthController],
    providers = [AuthService, JwtStrategy],
    exports = [JwtStrategy],
)]
pub struct AuthModule;

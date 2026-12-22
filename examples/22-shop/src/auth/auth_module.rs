//! Module of the authentication.

use std::time::Duration;

use pravel::prelude::*;
use pravel_auth::{JwtModule, JwtService, PasswordModule};
use pravel_throttler::{Throttler, ThrottlerModule, ThrottlerOptions};

use super::{AuthController, AuthService, Jwt, JwtStrategy};
use crate::users::UsersModule;

/// Names the rate limit of registration and login.
pub struct LoginLimit;

impl ModuleOptions for LoginLimit {
    type Options = ThrottlerOptions;
    type Imports = ();

    /// Allows each address 10 requests a minute on each route. Never fails.
    async fn create((): ()) -> Result<ThrottlerOptions> {
        Ok(ThrottlerOptions::new([Throttler::new(
            10,
            Duration::from_secs(60),
        )]))
    }
}

/// Owns registration and login. The global guard of `AppModule` needs the exported [`JwtStrategy`].
#[module(
    imports = [JwtModule<Jwt>, PasswordModule, ThrottlerModule<LoginLimit>, UsersModule],
    controllers = [AuthController],
    providers = [AuthService, JwtStrategy],
    exports = [JwtStrategy, JwtService<Jwt>],
)]
pub struct AuthModule;

//! Root module.

use pravel::prelude::*;
use pravel_auth::AuthGuard;

use crate::auth::{AuthModule, JwtStrategy};

/// Root module. The guard protects every route that does not say `public()`.
#[module(
    imports = [AuthModule],
    providers = [{ provide: APP_GUARD, use_class: AuthGuard<JwtStrategy> }],
)]
pub struct AppModule;

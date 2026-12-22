//! Root module and its limits.

use std::time::Duration;

use pravel::prelude::*;
use pravel_throttler::{Throttler, ThrottlerGuard, ThrottlerModule, ThrottlerOptions};

use crate::cats::CatsController;

/// The limits (`ThrottlerModule.forRoot`).
pub struct Limits;

impl ModuleOptions for Limits {
    type Options = ThrottlerOptions;
    type Imports = ();

    /// Three requests a minute for each client and route. Behind a proxy, also set `trusted_proxies`.
    async fn create((): ()) -> Result<ThrottlerOptions> {
        Ok(ThrottlerOptions::new([Throttler::new(
            3,
            Duration::from_secs(60),
        )]))
    }
}

/// Root module. The guard limits every route.
#[module(
    imports = [ThrottlerModule<Limits>],
    controllers = [CatsController],
    providers = [{ provide: APP_GUARD, use_class: ThrottlerGuard<Limits> }],
)]
pub struct AppModule;

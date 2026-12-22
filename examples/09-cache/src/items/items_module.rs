//! Module of the items feature.

use pravel::prelude::*;
use pravel_cache::CacheModule;

use super::{ItemsController, ItemsService};

/// Owns the items. `CacheModule` gives the cache and the interceptor.
#[module(
    imports = [CacheModule],
    controllers = [ItemsController],
    providers = [ItemsService],
)]
pub struct ItemsModule;

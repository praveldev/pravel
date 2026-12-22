//! Module of the cats feature.

use pravel::prelude::*;
use pravel_http_client::HttpModule;

use super::{CatApi, CatsController, CatsService, UpstreamController};

/// Owns the cats. `HttpModule<CatApi>` gives the client of that service.
#[module(
    imports = [HttpModule<CatApi>],
    controllers = [CatsController, UpstreamController],
    providers = [CatsService],
)]
pub struct CatsModule;

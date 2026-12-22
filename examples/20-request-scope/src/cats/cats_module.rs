//! Module of the cats feature.

use pravel::prelude::*;

use super::{CatsController, CatsService, Tenant};

/// Owns the cats. `RequestProvider<Tenant>` creates the instances.
#[module(
    controllers = [CatsController],
    providers = [RequestProvider<Tenant>, CatsService],
)]
pub struct CatsModule;

//! Module of the heroes feature.

use pravel::prelude::*;
use pravel_cqrs::CqrsModule;

use super::{HeroesController, HeroesHandlers, HeroesRepository};

/// Owns the heroes. `CqrsModule` gives the buses and finds the handlers.
#[module(
    imports = [CqrsModule],
    controllers = [HeroesController],
    providers = [HeroesRepository, HeroesHandlers],
)]
pub struct HeroesModule;

//! Root module.

use pravel::prelude::*;

use crate::heroes::HeroesModule;

/// Root module.
#[module(imports = [HeroesModule])]
pub struct AppModule;

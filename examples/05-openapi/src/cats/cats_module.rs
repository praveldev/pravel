//! Module of the cats feature.

use pravel::prelude::*;

use super::{CatsController, CatsService};

/// Owns the cats.
#[module(controllers = [CatsController], providers = [CatsService])]
pub struct CatsModule;

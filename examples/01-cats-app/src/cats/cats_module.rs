//! Module of the cats feature.

use pravel::prelude::*;

use super::{CatsController, CatsService};
use crate::database::DatabaseModule;

/// Owns the cats feature.
#[module(
    imports = [DatabaseModule],
    controllers = [CatsController],
    providers = [CatsService])]
pub struct CatsModule;

//! Root module.

use pravel::prelude::*;

use crate::health::HealthModule;

/// Root module.
#[module(imports = [HealthModule])]
pub struct AppModule;

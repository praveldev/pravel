//! Module of the health feature.

use pravel::prelude::*;
use pravel_terminus::TerminusModule;

use super::HealthController;

/// Owns the health route.
#[module(imports = [TerminusModule], controllers = [HealthController])]
pub struct HealthModule;

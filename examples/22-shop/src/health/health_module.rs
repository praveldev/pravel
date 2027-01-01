//! Module of the health check.

use pravel::prelude::*;
use pravel_terminus::TerminusModule;

use super::HealthController;

/// Owns the health check.
#[module(imports = [TerminusModule], controllers = [HealthController])]
pub struct HealthModule;

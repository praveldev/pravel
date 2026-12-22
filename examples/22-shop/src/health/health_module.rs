//! Module of the health check.

use pravel::prelude::*;
use pravel_terminus::TerminusModule;

use super::HealthController;
use crate::database::DatabaseModule;

/// Owns the health check.
#[module(imports = [DatabaseModule, TerminusModule], controllers = [HealthController])]
pub struct HealthModule;

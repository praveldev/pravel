//! Module of the health check.

use pravel::prelude::*;
use pravel_orm::OrmModule;
use pravel_terminus::TerminusModule;

use super::HealthController;
use crate::database::MainDb;

/// Owns the health check.
#[module(imports = [OrmModule<MainDb>, TerminusModule], controllers = [HealthController])]
pub struct HealthModule;

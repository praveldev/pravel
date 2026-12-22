//! Module of the tasks feature.

use pravel::prelude::*;

use super::TasksService;

/// Owns the service and exports it.
#[module(providers = [TasksService], exports = [TasksService])]
pub struct TasksModule;

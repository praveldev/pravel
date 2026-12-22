//! Module of the tasks feature.

use pravel::prelude::*;
use pravel_schedule::ScheduleModule;

use super::{TasksController, TasksService};

/// Owns the jobs. `ScheduleModule` finds them.
#[module(
    imports = [ScheduleModule],
    controllers = [TasksController],
    providers = [TasksService],
)]
pub struct TasksModule;

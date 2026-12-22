//! Root module.

use pravel::prelude::*;

use crate::tasks::{TasksModule, TasksService};

/// Root module. It exports what `main` asks the context for.
#[module(imports = [TasksModule], exports = [TasksService])]
pub struct AppModule;

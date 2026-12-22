//! Root module.

use pravel::prelude::*;

use crate::tasks::TasksModule;

/// Root module.
#[module(imports = [TasksModule])]
pub struct AppModule;

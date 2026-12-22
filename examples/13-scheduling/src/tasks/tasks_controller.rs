//! Shows what the jobs did.

use pravel::prelude::*;

use super::{TasksService, tasks_service::Runs};

/// Serves `/tasks`.
#[controller("tasks")]
impl TasksController {
    fn constructor(tasks: TasksService);

    /// Returns how many times each job ran.
    #[get]
    pub fn runs() -> Runs {
        self.tasks.runs()
    }
}

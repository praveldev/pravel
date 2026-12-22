//! A service that a script calls.

use std::sync::atomic::{AtomicBool, Ordering};

use pravel::prelude::*;

/// Runs the jobs of a command-line program.
pub struct TasksService {
    ready: AtomicBool,
}

#[injectable]
impl TasksService {
    /// Creates a service that is not ready.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            ready: AtomicBool::new(false),
        }
    }

    /// Returns the sum of the numbers. Fails before the module is initialized.
    pub fn sum(numbers: &[i64]) -> Result<i64> {
        if !self.ready.load(Ordering::SeqCst) {
            return Err(InternalServerErrorException::new("not initialized").into());
        }
        Ok(numbers.iter().sum())
    }
}

#[injectable]
impl OnModuleInit for TasksService {
    /// Gets ready. Lifecycle hooks run in a context as they do in a server.
    async fn on_module_init() -> Result<()> {
        self.ready.store(true, Ordering::SeqCst);
        Ok(())
    }
}

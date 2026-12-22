//! DM-R1, DM-R3: mistakes that the macro finds.

use pravel::prelude::*;

/// Runs a method at certain times.
mod jobs {
    use pravel::{Discovered, Outcome};

    /// A schedule.
    pub struct Schedule;

    /// Starts a schedule.
    pub fn cron(_expression: &str) -> Schedule {
        Schedule
    }

    impl Schedule {
        /// Adds a method.
        pub fn bind<F, Fut>(self, _found: &mut Discovered, _method: &'static str, _run: F)
        where
            F: Fn() -> Fut + Send + Sync + 'static,
            Fut: Future<Output: Outcome> + Send + 'static,
        {
        }
    }
}

use jobs::cron;

#[injectable]
impl Tasks {
    /// Borrows its parameter.
    #[on(cron("e"))]
    fn borrowed(_event: &String) {}

    /// Needs exclusive access to the class.
    #[cron("e")]
    fn exclusive(&mut self) {}

    /// Has `on` without an expression.
    #[on]
    fn no_expression() {}

    /// Has a trigger with `=`.
    #[cron = "e"]
    fn no_parentheses() {}
}

/// Class that is created by a job.
pub struct Created;

#[injectable]
impl Created {
    /// Creates the class.
    #[cron("e")]
    fn new() -> Self {
        Self
    }
}

/// Class with a job in the wrong block.
#[injectable]
pub struct Hooked;

#[injectable]
impl OnModuleInit for Hooked {
    /// Is a lifecycle hook.
    #[cron("e")]
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

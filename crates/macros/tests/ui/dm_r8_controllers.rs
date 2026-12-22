//! DM-R8: a class with such a method is a provider, not a controller.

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
    /// Does nothing.
    #[cron("e")]
    fn run() {}
}

/// Lists the class in the wrong place.
#[module(controllers = [Tasks])]
struct AppModule;

/// Never runs.
fn main() {}

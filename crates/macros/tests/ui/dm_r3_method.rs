//! DM-R3: a method that does not fit what the trigger calls.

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
    /// Takes an event that the trigger does not give.
    #[cron("e")]
    fn with_parameter(_event: String) {}
}

#[injectable]
impl Others {
    /// Returns a value that is no outcome.
    #[cron("e")]
    async fn no_outcome() -> u8 {
        1
    }
}

/// Never runs.
fn main() {}

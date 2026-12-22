//! DM-R5: classes that handle requests, and two blocks of one class.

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

#[controller("cats")]
impl Cats {
    /// Is a job in a controller.
    #[cron("e")]
    fn job() {}

    /// Is a route and a job.
    #[get]
    #[on(cron("e"))]
    fn both() -> String {
        String::new()
    }
}

/// Lives as long as a request.
pub struct PerRequest;

#[injectable(scope = REQUEST)]
impl PerRequest {
    /// Creates the class.
    fn new() -> Self {
        Self
    }

    /// Is a job in a class of a request.
    #[cron("e")]
    fn job(&self) {}
}

#[injectable]
impl Twice {
    /// Takes nothing.
    fn constructor();

    /// Is a job in the first block.
    #[cron("e")]
    fn first() {}
}

#[injectable]
impl Twice {
    /// Is a job in the second block.
    #[cron("e")]
    fn second() {}
}

/// Never runs.
fn main() {}

//! DM-R2: a missing import, argument or option is an error of rustc at that token.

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

/// The function is not imported.
#[injectable]
impl NotImported {
    /// Does nothing.
    #[interval(5)]
    fn run() {}
}

/// Imports the function.
mod imported {
    use super::jobs::cron;
    use pravel::prelude::*;

    #[injectable]
    impl NoArgument {
        /// Does nothing.
        #[cron]
        fn run() {}
    }

    #[injectable]
    impl NoOption {
        /// Does nothing.
        #[cron("e", zone = "UTC")]
        fn run() {}
    }
}

/// Never runs.
fn main() {}

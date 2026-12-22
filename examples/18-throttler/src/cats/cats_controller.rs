//! Three routes with three limits.

use std::time::Duration;

use pravel::prelude::*;
use pravel_throttler::{skip_throttle, throttle};

/// Serves `/cats`.
#[controller("cats")]
impl CatsController {
    /// Limited as the module says.
    #[get]
    pub fn find_all() -> Vec<String> {
        vec!["Tom".to_owned()]
    }

    /// Stricter (`@Throttle`): one request a minute.
    #[get("expensive")]
    #[apply(throttle(1, Duration::from_secs(60)))]
    pub fn expensive() -> String {
        "done".to_owned()
    }

    /// Not limited (`@SkipThrottle`).
    #[get("free")]
    #[apply(skip_throttle())]
    pub fn free() -> String {
        "free".to_owned()
    }
}

//! A trait that is not of pravel may have a method of that name, so rustc reports the hook (E0407).

use pravel::prelude::*;

/// A trait of the application.
pub trait Clock {}

/// Class.
#[injectable]
pub struct SystemClock;

#[injectable]
impl Clock for SystemClock {
    /// A hook.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}

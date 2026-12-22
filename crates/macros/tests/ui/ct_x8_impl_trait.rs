//! CT-X8: `impl Trait` as a dependency.

use pravel::prelude::*;

/// Tells the time.
pub trait Clock: Send + Sync + 'static {
    /// Returns the hour.
    fn hour(&self) -> u8;
}

#[injectable]
impl Auth {
    fn constructor(clock: impl Clock);

    /// Uses the field.
    pub fn hour() -> u8 {
        self.clock.hour()
    }
}

/// Lists the class, and adds no error.
#[module(providers = [Auth])]
struct Root;

/// Never runs.
fn main() {}

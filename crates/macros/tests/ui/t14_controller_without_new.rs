//! T14: controllers without `new` and without `#[injectable]`, listed in a module.

use pravel::prelude::*;

/// Controller with a field.
struct Cats {
    count: u32,
}

#[controller]
impl Cats {
    /// Returns the field.
    #[get]
    fn count(&self) -> u32 {
        self.count
    }
}

/// Controller without fields.
struct Dogs;

#[controller("dogs")]
impl Dogs {}

/// Lists the controller with a field.
#[module(controllers = [Cats])]
struct CatsModule;

/// Lists the controller without fields.
#[module(controllers = [Dogs])]
struct DogsModule;

/// Never runs.
fn main() {}

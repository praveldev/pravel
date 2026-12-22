//! U36: `#[cfg]` and other attributes where the generated code cannot follow them.

use std::sync::Arc;

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Has a conditional constructor.
struct Cats;

#[injectable]
impl Cats {
    /// Creates the class.
    #[cfg(not(windows))]
    fn new() -> Self {
        Self
    }
}

/// Has a conditional dependency.
struct Dogs;

#[injectable]
impl Dogs {
    /// Creates the class.
    fn new(#[cfg(not(windows))] _clock: Arc<Clock>) -> Self {
        Self
    }
}

/// Has a conditional field.
#[injectable]
struct Mice {
    #[cfg(not(windows))]
    clock: Arc<Clock>,
}

/// Has a conditional parameter.
struct Birds;

#[controller]
impl Birds {
    /// Has a conditional parameter.
    #[get]
    fn index(&self, #[cfg(not(windows))] #[query("a")] _a: Option<String>) {}
}

/// Has a conditional entry, an entry with a doc comment and one with another attribute.
#[module(
    providers = [
        #[cfg(windows)]
        Clock,
        /// Barks.
        Dogs,
        #[allow(unused)]
        Cats,
    ],
)]
struct Root;

/// Never runs.
fn main() {}

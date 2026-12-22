//! SF-X2: a field changed through an added `&self`, and other mistakes in a body, stay at the user's tokens.

use pravel::prelude::*;

/// Counts.
#[derive(Default)]
struct Counter {
    count: u32,
}

#[injectable]
impl Counter {
    /// Creates the class.
    fn new() -> Self {
        Self::default()
    }

    /// Needs `&mut self`.
    fn increase() {
        self.count += 1;
    }

    /// Reads a field that does not exist.
    fn missing() -> u32 {
        self.cuont
    }
}

#[controller]
impl Counts {
    fn constructor(counter: Counter);

    /// Returns another type.
    #[get]
    fn wrong() -> String {
        self.counter.count
    }
}

/// Never runs.
fn main() {}

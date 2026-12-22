//! T19: a transport context that cannot be cloned.

use pravel::prelude::*;

/// Context without `Clone`.
struct Origin;

/// Controller without fields.
struct Math;

#[controller]
impl Math {
    /// Reads the context.
    #[message_pattern("sum")]
    fn sum(&self, #[ctx] _origin: Origin) {}
}

/// Never runs.
fn main() {}

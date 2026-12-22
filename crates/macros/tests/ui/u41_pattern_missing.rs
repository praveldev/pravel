//! U41: a message handler without a pattern, or with several.

use pravel::prelude::*;

/// Controller without fields.
struct Math;

#[controller]
impl Math {
    /// Has no parentheses.
    #[message_pattern]
    fn bare(&self) {}

    /// Has empty parentheses.
    #[message_pattern()]
    fn empty(&self) {}

    /// Has two patterns.
    #[message_pattern("sum", "add")]
    fn two(&self) {}

    /// Has no parentheses.
    #[event_pattern]
    fn bare_event(&self) {}

    /// Has empty parentheses.
    #[event_pattern()]
    fn empty_event(&self) {}

    /// Has two patterns.
    #[event_pattern("created", "added")]
    fn two_events(&self) {}
}

/// Never runs.
fn main() {}

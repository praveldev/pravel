//! U43: an HTTP status on a message handler.

use pravel::prelude::*;

/// Controller without fields.
struct Math;

#[controller]
impl Math {
    /// Has a status.
    #[message_pattern("sum")]
    #[http_code(StatusCode::OK)]
    fn sum(&self) {}
}

/// Never runs.
fn main() {}

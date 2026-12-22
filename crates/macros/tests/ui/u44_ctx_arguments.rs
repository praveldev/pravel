//! U44: arguments on `#[ctx]`.

use pravel::prelude::*;

/// Controller without fields.
struct Math;

#[controller]
impl Math {
    /// Names the type in the attribute.
    #[message_pattern("sum")]
    fn sum(&self, #[ctx(TcpContext)] _ctx: TcpContext) {}
}

/// Never runs.
fn main() {}

//! U37: attributes of `#[controller]` inside `#[cfg_attr]`.

use pravel::prelude::*;

/// Has conditional attributes.
struct Fish;

#[controller]
impl Fish {
    /// Has a conditional route.
    #[cfg_attr(not(windows), get("a"))]
    fn route(&self) {}

    /// Has a conditional pipe and a conditional source.
    #[get("b")]
    #[cfg_attr(not(windows), must_use, use_pipes(ParseIntPipe))]
    fn index(&self, #[cfg_attr(not(windows), query("a"))] _a: Option<String>) {}

    /// Has a conditional guard inside another condition.
    #[get("c")]
    #[cfg_attr(not(windows), cfg_attr(not(test), use_guards(Clock)))]
    fn nested(&self) {}
}

/// Never runs.
fn main() {}

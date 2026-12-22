//! N4: something else in `ControllerBuilder::use_guards`.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

/// Uses the builder by hand.
impl Controller for Cats {
    type Injectables = ();

    /// Passes a string as a guard.
    fn routes((): ()) -> ControllerBuilder<Self> {
        ControllerBuilder::new("cats").use_guards("roles")
    }
}

/// Never runs.
fn main() {}

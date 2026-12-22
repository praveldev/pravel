//! EC-X7: blocks in the body of a function, for classes outside it.

#![deny(warnings)]

use pravel::prelude::*;

/// Is a class of the module.
#[injectable]
struct Dogs;

/// Has a class that the module of the function imports.
mod cats {
    use pravel::prelude::*;

    /// Is imported.
    #[injectable]
    pub struct Cats;
}

/// Has the function.
mod routes {
    use pravel::prelude::*;

    use super::{Dogs, cats::Cats};

    /// Has the blocks.
    pub fn declare() {
        #[injectable]
        impl CanActivate for Dogs {
            /// Lets everyone in.
            async fn can_activate(_ctx: &ExecutionContext) -> Result<bool> {
                Ok(true)
            }
        }

        #[controller]
        impl Cats {}
    }
}

/// Never runs.
fn main() {
    routes::declare();
}

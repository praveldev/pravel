//! EC-X2: the class of a block arrives through a glob import, and the block reads no field.

/// Declares the class.
mod users {
    use pravel::prelude::*;

    /// Is injectable.
    #[injectable]
    pub struct Users;

    /// Has further functions.
    mod helpers {
        use super::*;

        #[injectable]
        impl Users {
            /// Helper.
            pub fn count() -> usize {
                0
            }
        }
    }
}

/// Declares a controller.
mod cats {
    use pravel::prelude::*;

    /// Is injectable.
    #[injectable]
    pub struct Cats;

    /// Has the routes.
    mod routes {
        use super::*;

        #[controller]
        impl Cats {}
    }
}

/// Never runs.
fn main() {}

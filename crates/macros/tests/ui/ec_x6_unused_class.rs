//! EC-X6: a mistyped name, and one that is not imported, in blocks whose classes nobody names.

#![deny(dead_code)]

use pravel::prelude::*;

#[injectable]
impl Users {
    fn constructor();

    /// Is used.
    pub fn count() -> usize {
        0
    }
}

/// Mistypes the name.
mod common {
    use pravel::prelude::*;

    #[injectable]
    impl Interceptor for Userz {
        /// Does nothing.
        async fn intercept(_ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
            next.handle().await
        }
    }
}

/// Does not import the class.
mod routes {
    use pravel::prelude::*;

    #[controller]
    impl Users {}
}

/// Uses the class.
fn main() {
    Users::count();
}

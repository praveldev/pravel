//! CT-X13: a public class with a private dependency.

use pravel::prelude::*;

/// Classes of a feature.
pub mod feature {
    use super::*;

    /// Dependency.
    #[injectable]
    struct Users;

    #[injectable]
    impl Auth {
        fn constructor(users: Users);

        /// Uses the dependency.
        pub fn users() -> usize {
            Arc::strong_count(&self.users)
        }
    }
}

/// Never runs.
fn main() {}

//! K3: a route cannot return a borrow of its controller. rustc reports it; the macro adds nothing.

use pravel::prelude::*;

/// Controller with text of its own.
struct Cats {
    name: String,
}

#[controller]
impl Cats {
    /// Creates the controller.
    fn new() -> Self {
        Self {
            name: "Tom".to_owned(),
        }
    }

    /// Returns a borrow of `self`.
    #[get]
    fn name(&self) -> &str {
        &self.name
    }
}

/// Never runs.
fn main() {}

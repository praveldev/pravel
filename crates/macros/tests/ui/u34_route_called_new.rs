//! U34: A route method called `new`.

use pravel::prelude::*;

/// Controller with one route.
struct Cats;

#[controller]
impl Cats {
    /// Is not a constructor.
    #[get("new")]
    #[http_code(StatusCode::OK)]
    fn new(&self, #[query("a")] _a: String) -> String {
        String::new()
    }
}

/// Lists the controller.
#[module(controllers = [Cats])]
struct Root;

/// Never runs.
fn main() {}

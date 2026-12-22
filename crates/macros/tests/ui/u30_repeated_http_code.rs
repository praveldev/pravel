//! U30: `#[http_code]` twice.

use pravel::prelude::*;

/// Controller with one route.
struct Cats;

#[controller]
impl Cats {
    /// Has two status codes.
    #[get]
    #[http_code(StatusCode::OK)]
    #[http_code(StatusCode::CREATED)]
    fn index(&self) {}
}

/// Never runs.
fn main() {}

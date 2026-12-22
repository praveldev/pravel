//! CD-X5: `#[http_code]` on a route of another transport.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Has a status, which only HTTP knows.
    #[route(RouteBuilder::for_transport(ContextType::Custom("topic"), "news"))]
    #[http_code(StatusCode::OK)]
    fn index(&self) {}
}

/// Never runs.
fn main() {}

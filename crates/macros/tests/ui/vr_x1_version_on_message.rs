//! VR-X1: `#[version]` where no HTTP route is.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Handles a message.
    #[message_pattern("find")]
    #[version("2")]
    fn find(&self) {}
}

/// Controller without fields.
#[injectable]
struct Dogs;

#[controller]
#[version("1")]
impl Dogs {}

/// Controller without fields.
#[injectable]
struct Birds;

#[controller]
impl Birds {
    /// Handles something else.
    #[route(RouteBuilder::for_transport(ContextType::Custom("topic"), "news"))]
    #[version("2")]
    fn find(&self) {}
}

/// Never runs.
fn main() {}

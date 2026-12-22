//! CD-X3: `#[route]` next to another route attribute, and `#[route]` with other values.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Has `#[get]` second.
    #[route(RouteBuilder::get("a"))]
    #[get]
    fn first(&self) {}

    /// Has `#[route]` second.
    #[post]
    #[route(RouteBuilder::get("a"))]
    fn second(&self) {}

    /// Has no expression.
    #[route]
    fn empty(&self) {}
}

/// Controller whose routes do not start with a builder.
#[injectable]
struct Dogs;

#[controller]
impl Dogs {
    /// Has a path.
    #[route("dogs")]
    fn path(&self) {}
}

/// Never runs.
fn main() {}

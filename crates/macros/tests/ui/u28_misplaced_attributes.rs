//! U28: attributes of `#[controller]` in the wrong place.

use pravel::prelude::*;

/// Has method and parameter attributes on the block.
struct Cats;

#[controller]
#[get("cats")]
#[http_code(StatusCode::OK)]
#[param("id")]
impl Cats {}

/// Has them in the wrong place of a method.
struct Dogs;

#[controller]
impl Dogs {
    /// Has a parameter attribute.
    #[get("a")]
    #[query("page")]
    fn on_method(&self) {}

    /// Has a method attribute on a parameter.
    #[get("b/:id")]
    fn on_parameter(&self, #[use_pipes(ParseIntPipe)] #[param("id")] _id: i64) {}

    /// Has a parameter attribute on `self`.
    #[get("c")]
    fn on_self(#[param("id")] &self) {}
}

/// Never runs.
fn main() {}

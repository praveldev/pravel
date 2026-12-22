//! T11: a body type without `Deserialize`.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

/// Forgets `#[derive(Deserialize)]`.
struct CreateCatDto;

#[controller]
impl Cats {
    /// Reads the body.
    #[post]
    fn create(&self, #[body] _dto: CreateCatDto) {}
}

/// Never runs.
fn main() {}

//! U21: a number in `#[http_code]`.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Gives the status as in NestJS.
    #[post]
    #[http_code(204)]
    fn create(&self) {}
}

/// Never runs.
fn main() {}

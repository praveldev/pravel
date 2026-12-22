//! T11: a return type without `Serialize`.

use pravel::prelude::*;

/// Controller without fields.
struct Cats;

/// Forgets `#[derive(Serialize)]`.
struct Cat;

#[controller]
impl Cats {
    /// Returns a cat.
    #[get]
    async fn find(&self) -> Result<Cat> {
        Ok(Cat)
    }
}

/// Never runs.
fn main() {}

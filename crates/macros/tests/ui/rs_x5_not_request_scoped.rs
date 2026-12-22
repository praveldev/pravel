//! RS-X5: `#[request_scoped]` on a singleton.

use pravel::prelude::*;

/// A singleton.
#[injectable]
struct Database;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Takes the singleton.
    #[get]
    fn index(&self, #[request_scoped] _db: Arc<Database>) {}
}

/// Never runs.
fn main() {}

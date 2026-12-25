//! U48: a metadata value of another type than its key.

use pravel::{BODY_LIMIT, prelude::*};

/// Controller without fields.
struct Uploads;

#[controller("uploads")]
impl Uploads {
    /// Gives the limit as text instead of a number of bytes.
    #[post]
    #[set_metadata(BODY_LIMIT, "6mb")]
    fn create(&self) {}
}

/// Never runs.
fn main() {}

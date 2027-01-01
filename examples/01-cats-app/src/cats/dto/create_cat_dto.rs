//! Body of `POST /cats`.

use pravel::prelude::*;

/// Data needed to create a cat. A body that does not fit is answered with 400.
#[interface(request)]
#[derive(Debug)]
pub struct CreateCatDto {
    /// Unique name.
    pub name: String,
    /// Age in years.
    pub age: u32,
}

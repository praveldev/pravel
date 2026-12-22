//! Body of `POST /cats`.

use serde::Deserialize;

/// Data needed to create a cat. A body that does not fit is answered with 400.
#[derive(Debug, Deserialize)]
pub struct CreateCatDto {
    /// Unique name.
    pub name: String,
    /// Age in years.
    pub age: u32,
}

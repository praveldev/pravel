//! Types of the cats routes. Their `///` comments and `JsonSchema` make the schemas of the document.

use pravel_openapi::JsonSchema;
use serde::{Deserialize, Serialize};

/// A new cat.
#[derive(Deserialize, JsonSchema)]
pub struct CreateCatDto {
    /// What it answers to.
    pub name: String,
    /// Age in years.
    pub age: u32,
    /// Breed.
    pub breed: String,
}

/// A stored cat.
#[derive(Clone, Serialize, JsonSchema)]
pub struct Cat {
    /// Id.
    pub id: usize,
    /// What it answers to.
    pub name: String,
    /// Age in years.
    pub age: u32,
    /// Breed.
    pub breed: String,
}

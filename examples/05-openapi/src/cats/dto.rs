//! Types of the cats routes. `#[dto]` makes their schemas, with the `///` comments and the rules in them.

use pravel_validation::dto;

/// A new cat.
#[dto]
pub struct CreateCatDto {
    /// What it answers to.
    #[is_not_empty]
    pub name: String,
    /// Age in years.
    pub age: u32,
    /// Breed.
    #[is_not_empty]
    pub breed: String,
}

/// A stored cat.
#[dto(response)]
#[derive(Clone)]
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

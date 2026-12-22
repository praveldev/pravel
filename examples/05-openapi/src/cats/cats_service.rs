//! Keeps the cats in memory.

use std::sync::{Mutex, PoisonError};

use pravel::prelude::*;

use super::dto::{Cat, CreateCatDto};

/// The stored cats.
pub struct CatsService {
    cats: Mutex<Vec<Cat>>,
}

#[injectable]
impl CatsService {
    /// Starts with no cat.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            cats: Mutex::new(Vec::new()),
        }
    }

    /// Stores a cat.
    pub fn create(dto: CreateCatDto) -> Cat {
        let mut cats = self.cats.lock().unwrap_or_else(PoisonError::into_inner);
        let cat = Cat {
            id: cats.len() + 1,
            name: dto.name,
            age: dto.age,
            breed: dto.breed,
        };
        cats.push(cat.clone());
        cat
    }

    /// Returns one cat, if there is one with this id.
    pub fn find_one(id: usize) -> Option<Cat> {
        let cats = self.cats.lock().unwrap_or_else(PoisonError::into_inner);
        cats.iter().find(|cat| cat.id == id).cloned()
    }
}

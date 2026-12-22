//! What the heroes carry, in memory.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use pravel::prelude::*;

/// The items of each hero.
pub struct HeroesRepository {
    items: Mutex<HashMap<u32, Vec<String>>>,
}

#[injectable]
impl HeroesRepository {
    /// No hero has an item.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            items: Mutex::new(HashMap::new()),
        }
    }

    /// Gives a hero an item.
    pub fn add_item(&self, hero_id: u32, item: String) {
        let mut items = self.items.lock().unwrap_or_else(PoisonError::into_inner);
        items.entry(hero_id).or_default().push(item);
    }

    /// Returns what a hero carries.
    pub fn items(&self, hero_id: u32) -> Vec<String> {
        let items = self.items.lock().unwrap_or_else(PoisonError::into_inner);
        items.get(&hero_id).cloned().unwrap_or_default()
    }
}

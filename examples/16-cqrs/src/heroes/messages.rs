//! The commands, the query and the event.

use pravel_cqrs::{Command, Event, Query};

/// Kills a dragon.
pub struct KillDragon {
    /// The hero.
    pub hero_id: u32,
}

impl Command for KillDragon {
    type Output = ();
}

/// Gives the hero an item.
pub struct DropItem {
    /// The hero.
    pub hero_id: u32,
    /// The item.
    pub item: String,
}

impl Command for DropItem {
    type Output = ();
}

/// Asks what a hero carries.
pub struct GetItems {
    /// The hero.
    pub hero_id: u32,
}

impl Query for GetItems {
    type Output = Vec<String>;
}

/// A hero killed a dragon.
#[derive(Clone)]
pub struct HeroKilledDragon {
    /// The hero.
    pub hero_id: u32,
}

impl Event for HeroKilledDragon {}

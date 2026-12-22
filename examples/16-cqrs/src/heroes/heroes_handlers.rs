//! The handlers and the saga. A handler is a method, and several may be in one class.

use pravel::prelude::*;
use pravel_cqrs::{EventBus, command_handler, query_handler, saga};

use super::{
    HeroesRepository,
    messages::{DropItem, GetItems, HeroKilledDragon, KillDragon},
};

/// Handles everything about heroes.
#[injectable]
impl HeroesHandlers {
    fn constructor(events: EventBus, repository: HeroesRepository);

    /// Publishes that the dragon is dead. A real handler would change an aggregate first.
    #[command_handler]
    async fn kill_dragon(command: KillDragon) -> Result<()> {
        self.events.publish(HeroKilledDragon {
            hero_id: command.hero_id,
        });
        Ok(())
    }

    /// Gives the item.
    #[command_handler]
    async fn drop_item(command: DropItem) -> Result<()> {
        self.repository.add_item(command.hero_id, command.item);
        Ok(())
    }

    /// Answers what a hero carries.
    #[query_handler]
    async fn get_items(query: GetItems) -> Result<Vec<String>> {
        Ok(self.repository.items(query.hero_id))
    }

    /// The saga: a dead dragon drops an item. The command that it returns is executed.
    #[saga]
    fn dragon_killed(event: HeroKilledDragon) -> DropItem {
        let _ = &self.events;
        DropItem {
            hero_id: event.hero_id,
            item: "Ancient sword".to_owned(),
        }
    }
}

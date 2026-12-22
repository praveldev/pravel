//! Sends commands and queries. A bus names what it can send.

use pravel::prelude::*;
use pravel_cqrs::{CommandBus, QueryBus};

use super::messages::{GetItems, KillDragon};

/// Serves `/heroes`.
#[controller("heroes")]
impl HeroesController {
    fn constructor(commands: CommandBus<KillDragon>, queries: QueryBus<GetItems>);

    /// Kills a dragon. The item arrives after the answer, through the saga. Fails when the handler does.
    #[post(":id/kill")]
    pub async fn kill(id: u32) -> Result<()> {
        self.commands.execute(KillDragon { hero_id: id }).await
    }

    /// Returns what the hero carries.
    #[get(":id/items")]
    pub async fn items(id: u32) -> Result<Vec<String>> {
        self.queries.execute(GetItems { hero_id: id }).await
    }
}

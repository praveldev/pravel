//! A provider with state, which needs a constructor.

use pravel::prelude::*;
use tokio::sync::watch;

use super::Calculation;

/// The calculations that were reported to the service by events.
pub struct History {
    entries: watch::Sender<Vec<Calculation>>,
}

#[injectable]
impl History {
    /// Creates an empty history. `#[injectable]` on this block makes `new` the constructor, because the field is
    /// not a provider and cannot be injected.
    pub fn new() -> Self {
        Self {
            entries: watch::Sender::new(Vec::new()),
        }
    }

    /// Adds a calculation.
    pub fn record(calculation: Calculation) {
        self.entries
            .send_modify(|entries| entries.push(calculation));
    }

    /// Returns the calculations so far.
    pub fn all() -> Vec<Calculation> {
        self.entries.borrow().clone()
    }

    /// Waits until the history has at least `count` entries. Events are not answered, so a test waits for their effect
    /// with this instead of sleeping. Fails when the history is dropped first.
    pub async fn wait_for(count: usize) -> Result<(), watch::error::RecvError> {
        let mut receiver = self.entries.subscribe();
        receiver.wait_for(|entries| entries.len() >= count).await?;
        Ok(())
    }
}

impl Default for History {
    /// Creates an empty history.
    fn default() -> Self {
        Self::new()
    }
}

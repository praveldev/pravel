//! Module of the audio feature.

use pravel::prelude::*;
use pravel_queue::{QueueModule, QueueOptions};

use super::{AudioController, AudioProcessor};

/// Where the jobs are kept (`BullModule.forRoot`).
pub struct AppQueue;

impl ModuleOptions for AppQueue {
    type Options = QueueOptions;
    type Imports = ();

    /// In memory, or in the Redis of `REDIS_URL`. The store in memory loses its jobs when the program ends.
    async fn create((): ()) -> Result<QueueOptions> {
        Ok(std::env::var("REDIS_URL").map_or_else(|_| QueueOptions::memory(), QueueOptions::redis))
    }
}

/// Owns the queue and its processor.
#[module(
    imports = [QueueModule<AppQueue>],
    controllers = [AudioController],
    providers = [AudioProcessor],
)]
pub struct AudioModule;

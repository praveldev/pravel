//! The job and the worker (`@Processor('audio')`).

use std::sync::{Mutex, PoisonError};

use pravel::prelude::*;
use pravel_queue::{Job, JobData, process};
use serde::{Deserialize, Serialize};

/// The jobs of the queue `audio`.
#[derive(Serialize, Deserialize)]
pub struct Transcode {
    /// The file to transcode.
    pub file: String,
}

impl JobData for Transcode {
    const QUEUE: &'static str = "audio";
}

/// Works on the jobs and remembers what it did. A job can run twice, so the list has no duplicates.
pub struct AudioProcessor {
    done: Mutex<Vec<String>>,
}

#[injectable]
impl AudioProcessor {
    /// Has done nothing yet.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            done: Mutex::new(Vec::new()),
        }
    }

    /// Returns the files that were transcoded.
    pub fn done(&self) -> Vec<String> {
        self.lock().clone()
    }

    /// Pretends to transcode. An `Err` would fail the attempt.
    #[process("audio")]
    async fn transcode(&self, job: Job<Transcode>) -> Result<()> {
        tracing::info!("job {}: transcoding {}", job.id(), job.data.file);
        let mut done = self.lock();
        if !done.contains(&job.data.file) {
            done.push(job.data.file);
        }
        Ok(())
    }

    /// Locks the list, even after a panic of another thread.
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.done.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

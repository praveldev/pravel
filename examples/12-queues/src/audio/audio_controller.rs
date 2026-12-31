//! Adds jobs over HTTP.

use std::time::Duration;

use pravel::prelude::*;
use pravel_queue::{Backoff, JobOptions, Queue};
use pravel_validation::dto;

use super::{AudioProcessor, Transcode};

/// Body of `POST /audio/transcode`.
#[dto]
pub struct TranscodeDto {
    /// The file to transcode.
    #[is_not_empty]
    pub file: String,
}

/// Serves `/audio`.
#[controller("audio")]
impl AudioController {
    fn constructor(queue: Queue<Transcode>, processor: AudioProcessor);

    /// Adds a job with three attempts and answers at once. Fails when the store does.
    #[post("transcode")]
    #[http_code(StatusCode::ACCEPTED)]
    pub async fn transcode(dto: TranscodeDto) -> Result<()> {
        let options = JobOptions::new()
            .attempts(3)
            .backoff(Backoff::Fixed(Duration::from_secs(1)));
        self.queue
            .add_with(Transcode { file: dto.file }, options)
            .await?;
        Ok(())
    }

    /// Returns the files that were transcoded.
    #[get("done")]
    pub fn done() -> Vec<String> {
        self.processor.done()
    }
}

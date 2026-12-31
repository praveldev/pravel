//! The jobs.

use std::sync::atomic::{AtomicU32, Ordering};

use pravel::prelude::*;
use pravel_schedule::{cron, interval, timeout};
use pravel_validation::dto;

/// How many times each job ran.
#[dto(response)]
pub struct Runs {
    /// Runs of the cron job.
    pub cron: u32,
    /// Runs of the interval.
    pub interval: u32,
    /// Runs of the timeout.
    pub timeout: u32,
}

/// Holds the jobs.
pub struct TasksService {
    cron: AtomicU32,
    interval: AtomicU32,
    timeout: AtomicU32,
}

#[injectable]
impl TasksService {
    /// No job has run.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            cron: AtomicU32::new(0),
            interval: AtomicU32::new(0),
            timeout: AtomicU32::new(0),
        }
    }

    /// Returns the counters.
    pub fn runs(&self) -> Runs {
        Runs {
            cron: self.cron.load(Ordering::SeqCst),
            interval: self.interval.load(Ordering::SeqCst),
            timeout: self.timeout.load(Ordering::SeqCst),
        }
    }

    /// Runs every second (six fields: seconds first).
    #[cron("* * * * * *", name = "every-second")]
    async fn handle_cron(&self) -> Result<()> {
        self.cron.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// Runs every half second.
    #[interval(500)]
    async fn handle_interval(&self) -> Result<()> {
        self.interval.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// Runs once, 200 milliseconds after the start.
    #[timeout(200)]
    async fn handle_timeout(&self) -> Result<()> {
        self.timeout.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

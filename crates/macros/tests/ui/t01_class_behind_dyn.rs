//! T1: a class provided as `dyn Trait` is not visible under its own name.

use std::sync::Arc;

use pravel::prelude::*;

/// Gives the time.
trait Clock: Send + Sync {}

/// Clock of the machine.
#[injectable]
struct SystemClock;

impl Clock for SystemClock {}

/// Asks for the class.
struct CatsService;

#[injectable]
impl CatsService {
    /// Creates the service.
    fn new(_clock: Arc<SystemClock>) -> Self {
        Self
    }
}

/// Provides the trait only.
#[module(providers = [CatsService, { provide: dyn Clock, use_class: SystemClock }])]
struct CatsModule;

/// Never runs.
fn main() {}

//! HK-X4: more than the signal on a shutdown hook.

use pravel::prelude::*;

#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    async fn on_application_shutdown(signal: Option<ShutdownSignal>, url: String) -> Result<()> {
        Ok(())
    }

}

/// Never runs.
fn main() {}

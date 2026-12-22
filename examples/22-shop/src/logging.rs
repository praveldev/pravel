//! The log of both programs.

use tracing_subscriber::EnvFilter;

/// Writes one JSON object for each log line to stdout. `RUST_LOG` selects what is logged; the default is `info`.
pub fn init() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_env_filter(filter)
        .init();
}

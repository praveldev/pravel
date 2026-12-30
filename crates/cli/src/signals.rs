//! Ctrl-C and SIGTERM sent to the CLI in watch mode (rule CR8). Rust's standard library cannot catch a signal, so
//! `tokio` does, on threads of its own; the main loop looks at the result.

use std::sync::atomic::{AtomicU8, Ordering};

/// The exit code of the first signal received, or 0.
static FIRST: AtomicU8 = AtomicU8::new(0);

/// How many signals arrived.
static COUNT: AtomicU8 = AtomicU8::new(0);

/// Returns the exit code for the first signal received (130 for SIGINT, 143 for SIGTERM), or `None` before any.
pub fn received() -> Option<u8> {
    Some(FIRST.load(Ordering::SeqCst)).filter(|code| *code != 0)
}

/// Tells whether a second signal arrived, which asks to stop at once.
pub fn hurried() -> bool {
    COUNT.load(Ordering::SeqCst) > 1
}

/// Records that a signal arrived, with the exit code it stands for.
#[cfg(unix)]
fn record(code: u8) {
    FIRST
        .compare_exchange(0, code, Ordering::SeqCst, Ordering::SeqCst)
        .ok();
    COUNT.fetch_add(1, Ordering::SeqCst);
}

/// Starts catching SIGINT and SIGTERM, from now on. Fails with a message when a handler cannot be installed. Where
/// there are no such signals it does nothing.
pub fn install() -> Result<(), String> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        for (kind, code) in [
            (SignalKind::interrupt(), 130),
            (SignalKind::terminate(), 143),
        ] {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("cannot catch signals: {error}"))?;
            let (ready, wait) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("pravel-signals".to_owned())
                .spawn(move || {
                    runtime.block_on(async move {
                        match signal(kind) {
                            Ok(mut stream) => {
                                ready.send(Ok(())).ok();
                                while stream.recv().await.is_some() {
                                    record(code);
                                }
                            }
                            Err(error) => {
                                ready.send(Err(error.to_string())).ok();
                            }
                        }
                    });
                })
                .map_err(|error| format!("cannot catch signals: {error}"))?;
            wait.recv()
                .map_err(|error| format!("cannot catch signals: {error}"))?
                .map_err(|error| format!("cannot catch signals: {error}"))?;
        }
    }
    Ok(())
}

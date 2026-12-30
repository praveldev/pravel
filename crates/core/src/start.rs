//! The start of a program, and the check that applications are created after it.

use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::AppError;

/// Set once the program was started by an entry point of pravel. It holds for the whole process.
static STARTED: AtomicBool = AtomicBool::new(false);

/// Whether applications check the start: not in the tests of this crate, nor with `pravel-testing` in the build.
pub const CHECKED: bool = !cfg!(any(test, feature = "__testing"));

/// Records the start, for [`run`] and for an entry point on another runtime, such as the window of `pravel-app`.
pub fn mark_started() {
    STARTED.store(true, Ordering::SeqCst);
}

/// Fails with `AppError::NotStartedByMain` when no entry point of pravel started the program.
pub(crate) fn ensure_started() -> Result<(), AppError> {
    if CHECKED && !STARTED.load(Ordering::SeqCst) {
        return Err(AppError::NotStartedByMain);
    }
    Ok(())
}

/// Starts the program: runs `main` to completion on a multi-thread Tokio runtime with I/O and time enabled, and
/// returns its output. It is the `bootstrap()` call of a NestJS `main.ts`, and what `#[pravel::main]` writes.
///
/// An application can only be created after it: without it, `Factory` fails with [`AppError::NotStartedByMain`].
/// The environment variable `TOKIO_WORKER_THREADS` sets the number of worker threads.
///
/// Call it from a plain `fn main`, outside any Tokio runtime; Tokio panics otherwise. When the runtime cannot be
/// built, it prints one line to standard error and exits with status 1.
pub fn run<F: Future>(main: F) -> F::Output {
    mark_started();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_io()
        .enable_time()
        .build();
    match runtime {
        Ok(runtime) => runtime.block_on(main),
        Err(error) => {
            eprintln!(
                "{}: cannot start the Tokio runtime: {error}",
                pravel_common::NAMESPACE
            );
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::run;

    /// The future may use time and spawned tasks, and its output comes back.
    #[test]
    fn run_runs_a_future_with_time_and_tasks() {
        let output = run(async {
            let task = tokio::spawn(async { 20 + 1 });
            let waited = tokio::time::timeout(Duration::from_secs(30), task).await;
            tokio::time::sleep(Duration::from_millis(1)).await;
            waited.map(|joined| joined.map(|value| value * 2))
        });
        assert!(matches!(output, Ok(Ok(42))));
    }

    /// The future runs on a runtime that can reach the network driver, as `listen` needs.
    #[test]
    fn run_enables_io() {
        let bound = run(async { tokio::net::TcpListener::bind("127.0.0.1:0").await.is_ok() });
        assert!(bound);
    }
}

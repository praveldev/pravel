//! The server tasks of a running application.

use std::{future::Future, io, time::Duration};

use pravel_common::BoxFuture;
use tokio::{
    sync::watch,
    task::{JoinError, JoinSet},
};

use crate::AppError;

/// The server tasks of an application, and the signal that tells them to stop.
pub(crate) struct Servers {
    tasks: JoinSet<io::Result<()>>,
    stop: watch::Sender<()>,
}

impl Servers {
    /// Creates an empty set.
    pub(crate) fn new() -> Self {
        let (stop, _) = watch::channel(());
        Self {
            tasks: JoinSet::new(),
            stop,
        }
    }

    /// Returns a future that resolves when the servers must stop, also when this value is dropped.
    ///
    /// A dropped sender makes `changed` fail, which counts as a stop request: a cancelled `listen` stops its
    /// servers gracefully instead of aborting them.
    pub(crate) fn shutdown_signal(&self) -> BoxFuture<'static, ()> {
        let mut stop = self.stop.subscribe();
        Box::pin(async move {
            let _ = stop.changed().await;
        })
    }

    /// Runs a server in its own task.
    pub(crate) fn spawn(&mut self, server: impl Future<Output = io::Result<()>> + Send + 'static) {
        self.tasks.spawn(server);
    }

    /// Waits until a server ends by itself, forever when there is none. Fails with its error.
    ///
    /// Can be cancelled: a finished server is only taken out when its result is returned.
    pub(crate) async fn next_end(&mut self) -> Result<(), AppError> {
        match self.tasks.join_next().await {
            Some(joined) => server_result(joined),
            None => std::future::pending().await,
        }
    }

    /// Stops all servers and waits for them, at most for `limit`; then logs a warning and leaves them running.
    /// Returns their first error.
    pub(crate) async fn drain(&mut self, limit: Option<Duration>) -> Result<(), AppError> {
        // `send_replace` stores the value even when every receiver is gone.
        self.stop.send_replace(());
        let mut first = None;
        let wait = async {
            while let Some(joined) = self.tasks.join_next().await {
                if let Err(error) = server_result(joined) {
                    first.get_or_insert(error);
                }
            }
        };
        match limit {
            None => wait.await,
            Some(limit) => {
                if tokio::time::timeout(limit, wait).await.is_err() {
                    tracing::warn!("requests still running after {limit:?}; shutting down");
                }
            }
        }
        first.map_or(Ok(()), Err)
    }
}

impl Drop for Servers {
    /// Lets the tasks run on: a dropped `JoinSet` would abort them, and a request must run to completion.
    fn drop(&mut self) {
        self.tasks.detach_all();
    }
}

/// Merges a failure of the server task with a failure of the server.
fn server_result(result: Result<io::Result<()>, JoinError>) -> Result<(), AppError> {
    result.map_err(io::Error::other)?.map_err(AppError::Io)
}

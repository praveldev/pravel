//! In-memory stand-in for a database client.

use std::{
    collections::BTreeMap,
    error::Error,
    fmt,
    sync::{Mutex, MutexGuard, PoisonError},
};

use pravel::prelude::*;
use serde::Serialize;

/// A row of the cats table.
#[derive(Debug, Clone, Serialize)]
pub struct Cat {
    /// Primary key.
    pub id: i64,
    /// Unique name.
    pub name: String,
    /// Age in years.
    pub age: u32,
}

/// Failure of a database operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbError {
    /// A row with the same unique value exists.
    Conflict,
    /// The database is not connected.
    NotConnected,
}

impl fmt::Display for DbError {
    /// Describes the failure.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Conflict => "a row with the same unique value exists",
            Self::NotConnected => "the database is not connected",
        })
    }
}

impl Error for DbError {}

/// Database client. Providers are shared between requests, so the mutable part sits behind a lock.
pub struct Database {
    state: Mutex<State>,
}

/// What the client knows.
struct State {
    connected: bool,
    cats: BTreeMap<i64, Cat>,
    next_id: i64,
}

#[injectable]
impl Database {
    /// Creates a client that is not connected.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                connected: false,
                cats: BTreeMap::new(),
                next_id: 1,
            }),
        }
    }

    /// Reports whether the client is connected.
    pub fn is_connected() -> bool {
        self.lock().connected
    }

    /// Inserts a cat and returns its row. Fails when the name is taken or the client is not connected.
    pub async fn insert_cat(name: String, age: u32) -> Result<Cat, DbError> {
        let mut state = self.connection()?;
        if state.cats.values().any(|cat| cat.name == name) {
            return Err(DbError::Conflict);
        }
        let id = state.next_id;
        state.next_id += 1;
        let cat = Cat { id, name, age };
        state.cats.insert(id, cat.clone());
        Ok(cat)
    }

    /// Returns the cat with this id, or `None`. Fails when the client is not connected.
    pub async fn find_cat(id: i64) -> Result<Option<Cat>, DbError> {
        Ok(self.connection()?.cats.get(&id).cloned())
    }

    /// Locks the state. Fails when the client is not connected.
    fn connection() -> Result<MutexGuard<'_, State>, DbError> {
        let state = self.lock();
        if state.connected {
            Ok(state)
        } else {
            Err(DbError::NotConnected)
        }
    }

    /// Locks the state, even after a panic in another thread that held the lock.
    fn lock() -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[injectable]
impl OnModuleInit for Database {
    /// Connects. Never fails here; a real client would return its connection error.
    async fn on_module_init() -> Result<()> {
        self.lock().connected = true;
        tracing::info!("Database connected");
        Ok(())
    }
}

#[injectable]
impl OnApplicationShutdown for Database {
    /// Closes the connection. This hook runs after the last request, so no handler loses its database.
    async fn on_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> {
        self.lock().connected = false;
        tracing::info!("Database closed (signal: {signal:?})");
        Ok(())
    }
}

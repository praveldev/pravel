//! The connection pool.

use std::time::Duration;

use pravel::prelude::*;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tokio::time::timeout;

use crate::config::Config;

/// The connection pool, with migrations at the start and an orderly close.
pub struct Database {
    pool: PgPool,
    migrate: bool,
}

#[injectable]
impl Database {
    /// Prepares a pool of at most 10 connections that waits at most 2 seconds for one. Connects on first use. Fails
    /// when `DATABASE_URL` is not the URL of a PostgreSQL database; the message leaves it out, as it has a password.
    pub fn new(config: Arc<Config>) -> Result<Self> {
        let url = config.database_url.expose();
        // sqlx ignores the scheme, and a typo there would only show up as a timeout.
        let options = Some(url).filter(|url| url.starts_with("postgres"));
        let options: Option<PgConnectOptions> = options.and_then(|url| url.parse().ok());
        let options = options.ok_or_else(|| {
            InternalServerErrorException::new(
                "DATABASE_URL must be like postgres://user:password@host/name",
            )
        })?;
        let pool = PgPoolOptions::new()
            .max_connections(10)
            .acquire_timeout(Duration::from_secs(2))
            .connect_lazy_with(options);
        Ok(Self {
            pool,
            migrate: true,
        })
    }

    /// Uses an existing pool and runs no migrations, for tests.
    pub fn from_pool(pool: PgPool) -> Self {
        Self {
            pool,
            migrate: false,
        }
    }

    /// Returns the pool.
    pub fn pool() -> &PgPool {
        &self.pool
    }
}

#[injectable]
impl OnModuleInit for Database {
    /// Brings the tables up to date. Fails, and so stops the start, when the database cannot be reached or migrated.
    async fn on_module_init() -> Result<()> {
        if self.migrate {
            sqlx::migrate!().run(&self.pool).await?;
        }
        Ok(())
    }
}

#[injectable]
impl OnApplicationShutdown for Database {
    /// Closes the pool. This hook runs after the last request. Gives up after 5 seconds.
    async fn on_application_shutdown(_signal: Option<ShutdownSignal>) -> Result<()> {
        match timeout(Duration::from_secs(5), self.pool.close()).await {
            Ok(()) => tracing::info!("database closed"),
            Err(_) => tracing::warn!("some database connections did not close in time"),
        }
        Ok(())
    }
}

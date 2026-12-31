//! The one database of the shop (`TypeOrmModule.forRootAsync`).

use std::time::Duration;

use pravel::prelude::*;
use pravel_orm::{OrmOptions, sqlx};

use crate::config::{Config, ConfigModule};

/// Names the database. `OrmModule<MainDb>` connects to it, brings the tables up to date and closes it at shutdown.
pub struct MainDb;

impl ModuleOptions for MainDb {
    type Options = OrmOptions;
    type Imports = (Arc<ConfigModule>,);

    /// Takes the URL from the settings: at most 10 connections, waiting at most 2 seconds for one. The start fails
    /// when the database cannot be reached or migrated. Never fails itself.
    async fn create((config,): Self::Imports) -> Result<OrmOptions> {
        let url = config.get::<Config>().database_url.expose().clone();
        Ok(OrmOptions::new(url)
            .max_connections(10)
            .acquire_timeout(Duration::from_secs(2))
            .retry_attempts(1)
            // A connection that the server closed, as at a restart, is noticed before a query uses it.
            .connect_options(|options| {
                options.test_before_acquire(true);
            })
            // The migrations are SQL files, which `sqlx` records and locks, so that several nodes can start at once.
            .migrations_run(|db| async move {
                let pool = db.get_postgres_connection_pool();
                Ok(sqlx::migrate!().run(pool).await?)
            }))
    }
}

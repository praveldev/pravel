//! HTTP routes of the users.

use std::sync::atomic::{AtomicUsize, Ordering};

use pravel::prelude::*;
use pravel_config::ConfigService;

use super::dto::CreateUserDto;
use crate::config::AppConfig;

/// Serves `/users`.
pub struct UsersController {
    config: Arc<AppConfig>,
    created: AtomicUsize,
}

#[controller("users")]
impl UsersController {
    /// Takes the settings. `ConfigService` is here to show how one variable is read on its own.
    pub fn new(config: Arc<AppConfig>, variables: Arc<ConfigService>) -> Self {
        if variables.get::<String>("APP_NAME").ok().flatten().is_none() {
            tracing::info!("APP_NAME is not set, using {}", config.app_name);
        }
        Self {
            config,
            created: AtomicUsize::new(0),
        }
    }

    /// Accepts a user. Fails with 400 for a broken rule and with 409 when there is no place left.
    #[post]
    pub fn create(&self, dto: CreateUserDto) -> Result<String> {
        let number = self.created.fetch_add(1, Ordering::SeqCst) + 1;
        if number > self.config.max_users {
            return Err(ConflictException::new("The limit of users is reached").into());
        }
        Ok(format!(
            "{}: welcome {} ({}), user {number}",
            self.config.app_name, dto.name, dto.email
        ))
    }
}

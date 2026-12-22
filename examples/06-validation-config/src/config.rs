//! The settings (`registerAs`): read once, from the environment and a `.env` file of the current folder.

use pravel_config::FromEnv;

/// The settings of the application. A wrong value stops the start.
#[derive(FromEnv)]
pub struct AppConfig {
    /// `APP_NAME`, `Users` when it is not set.
    #[env(default = "Users")]
    pub app_name: String,
    /// `MAX_USERS`, 100 when it is not set.
    #[env(default = 100)]
    pub max_users: usize,
}

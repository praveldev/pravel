//! Module of the users feature.

use pravel::prelude::*;
use pravel_config::{ConfigFeature, ConfigModule};

use super::UsersController;
use crate::config::AppConfig;

/// Owns the users. `ConfigModule` gives `ConfigService`, `ConfigFeature` gives the typed struct.
#[module(
    imports = [ConfigModule, ConfigFeature<AppConfig>],
    controllers = [UsersController],
)]
pub struct UsersModule;

//! Settings of the shop. `ConfigFeature` reads them once, and the application does not start when they are wrong.

#[allow(clippy::module_inception)]
pub mod config;

pub use self::config::Config;

/// Provides [`Config`] (`ConfigModule.forFeature`).
pub type ConfigModule = pravel_config::ConfigFeature<Config>;

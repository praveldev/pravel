//! The module and its options.

use std::path::PathBuf;

use pravel::prelude::*;

use super::ConfigService;

/// The options of the module.
pub struct ConfigOptions {
    /// The folder that holds `<NODE_ENV>.env`.
    pub folder: PathBuf,
}

/// Provides [`ConfigService`]. The marker `O` stands for the call of `register`: two markers, two instances.
#[module(
    imports = [OptionsModule<O>],
    providers = [ConfigService<O>],
    exports = [ConfigService<O>],
)]
pub struct ConfigModule<O: ModuleOptions<Options = ConfigOptions>>;

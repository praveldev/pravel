//! Root module.

use pravel::prelude::*;

use crate::config::{ConfigModule, ConfigOptions, ConfigService};

/// The options that this application gives: `ConfigModule.register({ folder: './config' })`.
pub struct AppConfig;

impl ModuleOptions for AppConfig {
    type Options = ConfigOptions;
    type Imports = ();

    /// Points to the folder `config` of this example. Never fails.
    async fn create((): ()) -> Result<ConfigOptions> {
        Ok(ConfigOptions {
            folder: concat!(env!("CARGO_MANIFEST_DIR"), "/config").into(),
        })
    }
}

/// Serves `/`.
#[controller("")]
impl AppController {
    fn constructor(config: ConfigService<AppConfig>);

    /// Returns the message of the file.
    #[get]
    pub fn hello() -> Result<String> {
        self.config.get("HELLO_MESSAGE")
    }
}

/// Root module. It imports the configurable module with its marker.
#[module(imports = [ConfigModule<AppConfig>], controllers = [AppController])]
pub struct AppModule;

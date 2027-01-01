//! A global module written by hand, with the names that `pravel` exports.

use std::sync::Arc;

use pravel::{Factory, Global, Module, Result, global};

/// The key of the module's exports.
struct Key;

/// The provider that every module can take.
struct Config {
    port: u16,
}

/// The global module of [`Config`].
struct ConfigModule(Arc<Config>);

impl Module for ConfigModule {
    type Imports = ();

    /// Creates the provider. Never fails.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(Arc::new(Config { port: 3000 })))
    }
}

impl Global<Key> for Config {
    type Module = ConfigModule;

    /// Returns the shared `Config`.
    fn export(module: &ConfigModule) -> Arc<Self> {
        module.0.clone()
    }
}

/// A root that uses the provider without importing its module.
struct AppModule;

impl Module for AppModule {
    type Imports = ();

    /// Fails when the provider cannot be taken or has another value.
    async fn create((): ()) -> Result<Self> {
        let config = global::<Config, _>().await?;
        if config.port != 3000 {
            return Err(std::io::Error::other("another configuration").into());
        }
        Ok(Self)
    }
}

/// An application takes a global provider through the public names of `pravel`.
#[test]
fn a_module_takes_a_global_provider() {
    let created = pravel::run(async {
        Factory::create_application_context::<AppModule>()
            .await
            .map(|_| ())
    });
    assert!(created.is_ok(), "{created:?}");
}

//! DM-X4: the marker of a configurable module has options of another type.

use std::marker::PhantomData;

use pravel::{ModuleOptions, OptionsModule, prelude::*};

/// Settings of the database.
struct DbConfig {
    url: String,
}

/// The database configured by `O`.
struct Database<O> {
    _config: Arc<DbConfig>,
    _marker: PhantomData<fn() -> O>,
}

#[injectable]
impl<O: ModuleOptions<Options = DbConfig>> Database<O> {
    /// Creates the provider.
    fn new(config: Arc<DbConfig>) -> Self {
        let _ = &config.url;
        Self {
            _config: config,
            _marker: PhantomData,
        }
    }
}

/// Module configured by `O`.
#[module(imports = [OptionsModule<O>], providers = [Database<O>], exports = [Database<O>])]
struct DbModule<O: ModuleOptions<Options = DbConfig>>;

/// Options that are a text.
struct MainDb;

impl ModuleOptions for MainDb {
    type Options = String;
    type Imports = ();

    /// Returns the options.
    async fn create((): ()) -> Result<String> {
        Ok(String::new())
    }
}

/// Imports the module with it.
#[module(imports = [DbModule<MainDb>])]
struct Root;

/// Never runs.
fn main() {}

//! DM-X5: a provider of a configurable module asks for a type that is not its options.

use pravel::{ModuleOptions, OptionsModule, prelude::*};

/// Settings of the database.
struct DbConfig;

/// Settings of the application, which the module does not know.
struct Config;

/// Needs [`Config`].
#[injectable]
struct Database {
    _config: Arc<Config>,
}

/// Module configured by `O`.
#[module(imports = [OptionsModule<O>], providers = [Database])]
struct DbModule<O: ModuleOptions<Options = DbConfig>>;

/// Never runs.
fn main() {}

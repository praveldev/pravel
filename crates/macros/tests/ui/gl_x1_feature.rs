//! GL-X1: `#[global]` without the feature `global`, above and below `#[module]`. The modules are ordinary ones.

use pravel::prelude::*;

/// Provider.
#[injectable]
pub struct Database;

/// The attribute above.
#[global]
#[module(providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// The attribute below, with another mistake.
#[module(providers = [Database], exports = [Database])]
#[global(all)]
pub struct OtherModule;

/// Imports one of them, which has an export.
#[module(imports = [DatabaseModule], exports = [Database])]
pub struct AppModule;

/// Never runs.
fn main() {}

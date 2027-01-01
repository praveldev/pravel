//! GL6: a cycle through an alias and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// Another name of the provider.
pub trait Store: Send + Sync {}

impl Store for Database {}

/// The feature, which the global module imports.
#[module(providers = [{ provide: dyn Store, use_existing: Database }])]
pub struct FeatureModule;

/// Global module.
#[global]
#[module(imports = [FeatureModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

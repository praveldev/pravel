//! GL6: a cycle through an export and a global module.

use pravel::prelude::*;

/// Global provider.
#[injectable]
pub struct Database;

/// The feature, which the global module imports through another one.
#[module(exports = [Database])]
pub struct FeatureModule;

/// Between the two, because the global module would have two sources of what it imports from the feature.
#[module(imports = [FeatureModule])]
pub struct MiddleModule;

/// Global module.
#[global]
#[module(imports = [MiddleModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

/// Never runs.
fn main() {}

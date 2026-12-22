//! T4: two modules import each other.

use pravel::prelude::*;

/// Imports [`DogsModule`].
#[module(imports = [DogsModule])]
struct CatsModule;

/// Imports [`CatsModule`].
#[module(imports = [CatsModule])]
struct DogsModule;

/// Never runs.
fn main() {}

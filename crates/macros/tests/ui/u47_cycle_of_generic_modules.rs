//! U47: two generic modules import each other. The module that names their parameter finds it.

use pravel::prelude::*;

/// Imports [`DogsModule`].
#[module(imports = [DogsModule<O>])]
struct CatsModule<O: 'static>;

/// Imports [`CatsModule`].
#[module(imports = [CatsModule<O>])]
struct DogsModule<O: 'static>;

/// Imports one of them.
#[module(imports = [CatsModule<u8>])]
struct Root;

/// Never runs.
fn main() {}

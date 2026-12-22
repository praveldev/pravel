//! Root module.

use pravel::prelude::*;

use crate::cats::CatsModule;

/// Root module.
#[module(imports = [CatsModule])]
pub struct AppModule;

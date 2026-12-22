//! Root module.

use pravel::prelude::*;

use crate::items::ItemsModule;

/// Root module.
#[module(imports = [ItemsModule])]
pub struct AppModule;

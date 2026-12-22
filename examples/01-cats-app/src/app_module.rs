//! Root module.

use pravel::prelude::*;

use crate::{cats::CatsModule, database::DatabaseModule};

/// Root module. It only gathers the others.
#[module(imports = [DatabaseModule, CatsModule])]
pub struct AppModule;

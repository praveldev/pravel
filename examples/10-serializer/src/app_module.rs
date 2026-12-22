//! Root module.

use pravel::prelude::*;

use crate::users::UsersModule;

/// Root module.
#[module(imports = [UsersModule])]
pub struct AppModule;

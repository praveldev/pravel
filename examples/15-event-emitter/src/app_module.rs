//! Root module.

use pravel::prelude::*;

use crate::orders::OrdersModule;

/// Root module.
#[module(imports = [OrdersModule])]
pub struct AppModule;

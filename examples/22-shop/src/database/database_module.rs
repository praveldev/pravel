//! Module of the database.

use pravel::prelude::*;

use super::Database;
use crate::config::ConfigModule;

/// Owns the only connection pool.
#[module(imports = [ConfigModule], providers = [Database], exports = [Database])]
pub struct DatabaseModule;

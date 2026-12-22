//! Module that owns the database.

use pravel::prelude::*;

use super::Database;

/// Owns the [`Database`] and exports it. The macro finds the lifecycle hooks of the database.
#[module(providers = [Database], exports = [Database])]
pub struct DatabaseModule;

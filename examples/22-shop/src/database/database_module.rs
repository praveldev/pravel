//! The database, for the whole shop (`@Global()`).

use pravel::prelude::*;
use pravel_orm::{Database, OrmModule};

use super::MainDb;

/// Connects once and makes [`Database<MainDb>`] available in every module, so that no feature imports it. The root
/// imports it.
#[global]
#[module(imports = [OrmModule<MainDb>], exports = [Database<MainDb>])]
pub struct DatabaseModule;

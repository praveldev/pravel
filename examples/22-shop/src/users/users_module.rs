//! Module of the accounts.

use pravel::prelude::*;

use super::UsersService;
use crate::database::DatabaseModule;

/// Owns the accounts.
#[module(imports = [DatabaseModule], providers = [UsersService], exports = [UsersService])]
pub struct UsersModule;

//! Module of the users feature.

use pravel::prelude::*;
use pravel_auth::PasswordModule;

use super::UsersService;

/// Owns the accounts and exports the service.
#[module(imports = [PasswordModule], providers = [UsersService], exports = [UsersService])]
pub struct UsersModule;

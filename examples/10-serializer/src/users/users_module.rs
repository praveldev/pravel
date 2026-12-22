//! Module of the users feature.

use pravel::prelude::*;

use super::UsersController;

/// Owns the users.
#[module(controllers = [UsersController])]
pub struct UsersModule;

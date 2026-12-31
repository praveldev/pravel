//! Module of the accounts.

use pravel::prelude::*;
use pravel_orm::{OrmModule, Repository};

use super::{Account, UsersService};
use crate::database::MainDb;

/// Owns the accounts.
#[module(
    imports = [OrmModule<MainDb>],
    providers = [Repository<Account, MainDb>, UsersService],
    exports = [UsersService],
)]
pub struct UsersModule;

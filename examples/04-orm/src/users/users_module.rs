//! Module of the users feature.

use pravel::prelude::*;
use pravel_orm::{OrmModule, Repository};

use super::{UsersController, UsersService, user_entity::Entity};
use crate::database::MainDb;

/// Owns the users. The repository is listed in `providers` (`TypeOrmModule.forFeature`).
#[module(
    imports = [OrmModule<MainDb>],
    controllers = [UsersController],
    providers = [Repository<Entity, MainDb>, UsersService],
)]
pub struct UsersModule;

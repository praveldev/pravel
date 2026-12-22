//! Root module.

use pravel::prelude::*;
use pravel_orm::OrmExceptionFilter;

use crate::users::UsersModule;

/// Root module. The filter answers database errors, such as a taken email, without their details.
#[module(
    imports = [UsersModule],
    providers = [{ provide: APP_FILTER, use_class: OrmExceptionFilter }],
)]
pub struct AppModule;

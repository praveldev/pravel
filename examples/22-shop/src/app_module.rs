//! Root module of the shop.

use pravel::prelude::*;
use pravel_auth::AuthGuard;

use crate::{
    auth::{AuthModule, JwtStrategy},
    common::{DbErrorFilter, LoggingInterceptor, TimeoutInterceptor},
    config::{Config, ConfigModule},
    database::DatabaseModule,
    health::HealthModule,
    orders::OrdersModule,
    products::ProductsModule,
};

/// Root module of the shop. The global components are here, so that a test can use a feature module without them.
/// They apply to HTTP only: a connected microservice does not inherit them.
#[module(
    imports = [ConfigModule, DatabaseModule, AuthModule, ProductsModule, OrdersModule, HealthModule],
    providers = [
        { provide: APP_GUARD, use_class: AuthGuard<JwtStrategy> },
        { provide: APP_INTERCEPTOR, use_class: LoggingInterceptor },
        { provide: APP_INTERCEPTOR, use_class: TimeoutInterceptor },
        { provide: APP_FILTER, use_class: DbErrorFilter },
    ],
    exports = [Config],
)]
pub struct AppModule;

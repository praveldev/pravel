//! Module of the products.

use pravel::prelude::*;

use super::{PgProductRepository, ProductRepository, ProductsController, ProductsService};
use crate::database::DatabaseModule;

/// Owns the products.
#[module(
    imports = [DatabaseModule],
    controllers = [ProductsController],
    providers = [
        { provide: dyn ProductRepository, use_class: PgProductRepository },
        ProductsService,
    ],
)]
pub struct ProductsModule;

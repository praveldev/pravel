//! Module of the products.

use pravel::prelude::*;
use pravel_orm::Repository;

use super::{Product, ProductRepository, ProductsController, ProductsService};
use crate::database::MainDb;

/// Owns the products.
#[module(
    controllers = [ProductsController],
    providers = [
        { provide: dyn ProductRepository, use_class: Repository<Product, MainDb> },
        ProductsService,
    ],
)]
pub struct ProductsModule;

//! Module of the products feature.

use pravel::prelude::*;
use pravel_orm::{OrmModule, Repository};

use super::{Product, ProductsController, ProductsService};
use crate::database::MainDb;

/// Owns the products feature.
#[module(
    imports = [OrmModule<MainDb>],
    controllers = [ProductsController],
    providers = [ProductsService, Repository<Product, MainDb>],
)]
pub struct ProductsModule;

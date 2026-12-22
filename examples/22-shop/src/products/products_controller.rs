//! The routes of the products.

use pravel::prelude::*;
use pravel_auth::{public, roles};

use super::{Product, ProductsService, dto::CreateProductDto};
use crate::{
    common::{Page, Paged},
    users::Role,
};

/// Serves `/products`.
#[controller("products")]
impl ProductsController {
    fn constructor(products: ProductsService);

    /// Returns one page of the products. Fails with 400 when the page is invalid.
    #[get]
    #[apply(public())]
    pub async fn find_all(page: Page) -> Result<Paged<Product>> {
        self.products.page(page).await
    }

    /// Returns one product. Fails with 404 when there is none.
    #[get(":id")]
    #[apply(public())]
    pub async fn find_one(id: i64) -> Result<Product> {
        self.products.find_one(id).await
    }

    /// Adds a product, for administrators. Fails with 400 when a rule is broken and with 409 when the name is taken.
    #[post]
    #[apply(roles(&[Role::Admin]))]
    pub async fn create(dto: CreateProductDto) -> Result<Product> {
        self.products.create(dto).await
    }
}

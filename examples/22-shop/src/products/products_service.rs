//! Business logic of the products.

use pravel::prelude::*;

use super::{Product, ProductRepository, dto::CreateProductDto};
use crate::common::{Page, Paged};

/// Lists, finds and creates products.
#[injectable]
impl ProductsService {
    fn constructor(products: dyn ProductRepository);

    /// Returns one page. Fails when the database does.
    pub async fn page(page: Page) -> Result<Paged<Product>> {
        Ok(page.of(self.products.page(page).await?))
    }

    /// Returns one product. Fails with 404 when there is none.
    pub async fn find_one(id: i64) -> Result<Product> {
        let product = self.products.find(id).await?;
        product.ok_or_else(|| NotFoundException::new(format!("Product {id} not found")).into())
    }

    /// Stores a product. Fails with the error of the database when the name is taken.
    pub async fn create(dto: CreateProductDto) -> Result<Product> {
        self.products.insert(dto).await
    }
}

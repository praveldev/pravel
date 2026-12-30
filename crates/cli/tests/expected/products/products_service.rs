//! Business logic of the products feature.

use pravel::prelude::*;
use pravel_orm::{FindOptions, Repository};

use super::{CreateProductDto, FindProductsDto, Product, ProductsPage, UpdateProductDto, product};
use crate::database::MainDb;

/// Business logic of the products feature. A missing row is a 404 and a taken unique value a 409, through the
/// `OrmExceptionFilter` of the controller.
#[injectable]
impl ProductsService {
    fn constructor(products: Repository<Product, MainDb>);

    /// Stores a new row. Fails when a unique value is taken.
    pub async fn create(dto: CreateProductDto) -> Result<Product> {
        self.products.insert(dto).await
    }

    /// Returns one page, the oldest row first.
    pub async fn find_all(query: FindProductsDto) -> Result<ProductsPage> {
        let (page, limit) = (query.page.unwrap_or(1), query.limit.unwrap_or(20));
        let options = FindOptions::<product::Entity>::new()
            .order_by_asc(product::Column::Id)
            .skip(page.saturating_sub(1) * limit)
            .take(limit);
        let (items, total) = self.products.find_and_count(options).await?;
        Ok(ProductsPage { items, total })
    }

    /// Returns one row. Fails when there is none.
    pub async fn find_one(id: i64) -> Result<Product> {
        self.products.find_one_by_id_or_fail(id).await
    }

    /// Changes the fields that are set. Fails when there is no such row or a unique value is taken.
    pub async fn update(id: i64, dto: UpdateProductDto) -> Result<Product> {
        self.products.update_by_id(id, dto).await
    }

    /// Deletes a row. Fails when there is none.
    pub async fn remove(id: i64) -> Result<()> {
        self.products.delete_by_id_or_fail(id).await
    }
}

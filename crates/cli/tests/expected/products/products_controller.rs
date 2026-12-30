//! HTTP routes of the products feature.

use pravel::prelude::*;
use pravel_orm::OrmExceptionFilter;

use super::{
    CreateProductDto, FindProductsDto, Product, ProductsPage, ProductsService, UpdateProductDto,
};

/// Serves `/products`.
#[controller("products")]
#[use_filters(OrmExceptionFilter)]
impl ProductsController {
    fn constructor(products_service: ProductsService);

    /// Answers `POST /products`.
    #[post]
    pub async fn create(dto: CreateProductDto) -> Result<Product> {
        self.products_service.create(dto).await
    }

    /// Answers `GET /products?page=1&limit=20`.
    #[get]
    pub async fn find_all(query: FindProductsDto) -> Result<ProductsPage> {
        self.products_service.find_all(query).await
    }

    /// Answers `GET /products/:id`.
    #[get(":id")]
    pub async fn find_one(id: i64) -> Result<Product> {
        self.products_service.find_one(id).await
    }

    /// Answers `PATCH /products/:id`.
    #[patch(":id")]
    pub async fn update(id: i64, dto: UpdateProductDto) -> Result<Product> {
        self.products_service.update(id, dto).await
    }

    /// Answers `DELETE /products/:id`.
    #[delete(":id")]
    #[http_code(StatusCode::NO_CONTENT)]
    pub async fn remove(id: i64) -> Result<()> {
        self.products_service.remove(id).await
    }
}

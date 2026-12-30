//! What the products routes receive and return.

use pravel_orm::prelude::*;
use pravel_validation::dto;

use super::{Product, product};

/// Body of `POST /products`.
#[dto]
#[derive(DeriveIntoActiveModel)]
#[sea_orm(active_model = "product::ActiveModel")]
pub struct CreateProductDto {
    #[is_not_empty]
    pub name: String,
    pub price: i64,
    pub stock: i64,
}

/// Body of `PATCH /products/:id`. A field that is not sent, or is `null`, stays as it is.
#[dto]
#[derive(DeriveIntoActiveModel)]
#[sea_orm(active_model = "product::ActiveModel")]
pub struct UpdateProductDto {
    #[is_not_empty]
    pub name: Option<String>,
    pub price: Option<i64>,
    pub stock: Option<i64>,
}

/// Query of `GET /products`: `?page=1&limit=20`.
#[dto]
pub struct FindProductsDto {
    #[min(1)]
    #[max(100_000)]
    pub page: Option<u64>,
    #[min(1)]
    #[max(100)]
    pub limit: Option<u64>,
}

/// One page of products.
#[dto(response)]
pub struct ProductsPage {
    pub items: Vec<Product>,
    /// How many there are on all pages.
    pub total: u64,
}

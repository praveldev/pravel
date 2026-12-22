//! Access to the products, behind a trait that a test can replace.

use pravel::{BoxFuture, prelude::*};
use pravel_openapi::JsonSchema;
use serde::Serialize;
use sqlx::FromRow;

use super::dto::CreateProductDto;
use crate::{common::Page, database::Database};

/// Something that the shop sells.
#[derive(Debug, Clone, Serialize, JsonSchema, FromRow)]
pub struct Product {
    /// Primary key.
    pub id: i64,
    /// Unique name.
    pub name: String,
    /// Price of one piece in cents.
    pub price_cents: i64,
    /// Pieces that can still be sold.
    pub stock: i64,
}

/// Reads and writes products.
///
/// The methods return a `BoxFuture` because a trait with `async fn` cannot be used as `dyn ProductRepository`.
pub trait ProductRepository: Send + Sync {
    /// Returns one page, ordered by id, and the number of all products. Fails when the database does.
    fn page(&self, page: Page) -> BoxFuture<'_, Result<(Vec<Product>, i64)>>;
    /// Returns one product, or `None` when there is none. Fails when the database does.
    fn find(&self, id: i64) -> BoxFuture<'_, Result<Option<Product>>>;
    /// Stores a product. Fails with the error of the database when the name is taken.
    fn insert(&self, product: CreateProductDto) -> BoxFuture<'_, Result<Product>>;
}

/// Keeps the products in PostgreSQL.
#[injectable]
impl PgProductRepository {
    fn constructor(database: Database);
}

impl ProductRepository for PgProductRepository {
    /// Asks for the page and the number in two statements.
    fn page(&self, page: Page) -> BoxFuture<'_, Result<(Vec<Product>, i64)>> {
        Box::pin(async move {
            let pool = self.database.pool();
            let sql =
                "SELECT id, name, price_cents, stock FROM products ORDER BY id LIMIT $1 OFFSET $2";
            let select = sqlx::query_as(sql).bind(page.limit).bind(page.offset());
            let products = select.fetch_all(pool).await?;
            let count = sqlx::query_scalar("SELECT count(*) FROM products");
            Ok((products, count.fetch_one(pool).await?))
        })
    }

    /// Finds the product by its primary key.
    fn find(&self, id: i64) -> BoxFuture<'_, Result<Option<Product>>> {
        Box::pin(async move {
            let sql = "SELECT id, name, price_cents, stock FROM products WHERE id = $1";
            let select = sqlx::query_as(sql).bind(id);
            Ok(select.fetch_optional(self.database.pool()).await?)
        })
    }

    /// Inserts one row.
    fn insert(&self, product: CreateProductDto) -> BoxFuture<'_, Result<Product>> {
        Box::pin(async move {
            let sql = "INSERT INTO products (name, price_cents, stock) VALUES ($1, $2, $3) \
                       RETURNING id, name, price_cents, stock";
            let insert = sqlx::query_as(sql)
                .bind(product.name)
                .bind(product.price_cents)
                .bind(product.stock);
            Ok(insert.fetch_one(self.database.pool()).await?)
        })
    }
}

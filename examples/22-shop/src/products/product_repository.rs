//! Access to the products, behind a trait that a test can replace.

use pravel::{BoxFuture, prelude::*};
use pravel_orm::{FindOptions, Repository};

use super::{Product, dto::CreateProductDto, product};
use crate::{common::Page, database::MainDb};

/// Reads and writes products.
///
/// The methods return a `BoxFuture` because a trait with `async fn` cannot be used as `dyn ProductRepository`.
pub trait ProductRepository: Send + Sync {
    /// Returns one page, ordered by id, and the number of all products. Fails when the database does.
    fn page(&self, page: Page) -> BoxFuture<'_, Result<(Vec<Product>, u64)>>;
    /// Returns one product, or `None` when there is none. Fails when the database does.
    fn find(&self, id: i64) -> BoxFuture<'_, Result<Option<Product>>>;
    /// Stores a product. Fails with the error of the database when the name is taken.
    fn insert(&self, product: CreateProductDto) -> BoxFuture<'_, Result<Product>>;
}

/// Keeps the products in PostgreSQL: the repository of `pravel-orm` is the implementation.
impl ProductRepository for Repository<Product, MainDb> {
    /// Asks for the page and the number in two statements.
    fn page(&self, page: Page) -> BoxFuture<'_, Result<(Vec<Product>, u64)>> {
        let options = FindOptions::new()
            .order_by_asc(product::Column::Id)
            .skip(page.offset())
            .take(page.size());
        Box::pin(self.find_and_count(options))
    }

    /// Finds the product by its primary key.
    fn find(&self, id: i64) -> BoxFuture<'_, Result<Option<Product>>> {
        Box::pin(self.find_one_by_id(id))
    }

    /// Inserts one row. This calls `insert` of `Repository` itself, which wins over this method.
    fn insert(&self, product: CreateProductDto) -> BoxFuture<'_, Result<Product>> {
        Box::pin(self.insert(product))
    }
}

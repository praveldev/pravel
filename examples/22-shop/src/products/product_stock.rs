//! Taking pieces out of the stock.

use pravel::prelude::*;
use pravel_orm::{
    prelude::*,
    sea_orm::sea_query::{Expr, ExprTrait},
};

use super::{Product, product};
use crate::database::MainDb;

/// The products, as an order sees them.
#[repository(Product, MainDb)]
impl ProductStock {
    /// Takes `quantity` pieces and returns the price of one, or `None` when the product is missing or has too few.
    /// One `UPDATE` checks and takes, so that two orders cannot get the same piece. Fails when the database does.
    pub async fn take(id: i64, quantity: i64) -> Result<Option<i64>> {
        // `decrement` of `Repository` is as safe, but does not return the price: that would be a second statement.
        let update = product::Entity::update_many()
            .col_expr(
                product::Column::Stock,
                Expr::col(product::Column::Stock).sub(quantity),
            )
            .filter(product::Column::Id.eq(id))
            .filter(product::Column::Stock.gte(quantity));
        let taken = update.exec_with_returning(self.connection()).await?;
        Ok(taken.first().map(|product| product.price_cents))
    }
}

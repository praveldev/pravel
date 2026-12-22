//! Business logic of the orders.

use pravel::prelude::*;

use super::{Order, OrderDetails, dto::CreateOrderDto};
use crate::{
    auth::AuthUser,
    common::{Page, Paged},
    database::Database,
    messages::{OrderPlaced, QuoteShipping, ShipmentDispatched},
    shipping::ShippingClient,
};

/// Places, finds and updates orders.
#[injectable]
impl OrdersService {
    fn constructor(database: Database, shipping: ShippingClient);

    /// Places an order: asks for the shipping price, then takes the stock and stores the order in one transaction,
    /// then reports the order. No transaction is open while another service is asked. Fails with 409 when a product
    /// is missing or sold out, and like [`ShippingClient::quote`].
    pub async fn place(user: AuthUser, dto: CreateOrderDto) -> Result<Order> {
        let CreateOrderDto { country, mut items } = dto;
        let quantity = items.iter().map(|item| item.quantity).sum();
        let request = QuoteShipping {
            country: country.clone(),
            quantity,
        };
        let shipping_cents = self.shipping.quote(request).await?.shipping_cents;

        // Every early return drops the transaction, which rolls it back.
        let mut transaction = self.database.pool().begin().await?;
        // Rows are locked in the order of their ids, so that two orders cannot wait for each other.
        items.sort_by_key(|item| item.product_id);
        let mut total = Some(shipping_cents);
        let mut prices = Vec::with_capacity(items.len());
        for item in &items {
            let sql = "UPDATE products SET stock = stock - $1 WHERE id = $2 AND stock >= $1 RETURNING price_cents";
            let take = sqlx::query_scalar(sql)
                .bind(item.quantity)
                .bind(item.product_id);
            let price: Option<i64> = take.fetch_optional(&mut *transaction).await?;
            let price = price.ok_or_else(|| {
                let id = item.product_id;
                ConflictException::new(format!("Product {id} is missing or sold out"))
            })?;
            total = total.and_then(|total| price.checked_mul(item.quantity)?.checked_add(total));
            prices.push(price);
        }
        let total = total.ok_or_else(|| BadRequestException::new("The order is too large"))?;
        let sql = "INSERT INTO orders (user_id, country, shipping_cents, total_cents) VALUES ($1, $2, $3, $4) \
                   RETURNING id, status, country, shipping_cents, total_cents, tracking_code";
        let insert = sqlx::query_as(sql)
            .bind(user.id)
            .bind(&country)
            .bind(shipping_cents)
            .bind(total);
        let order: Order = insert.fetch_one(&mut *transaction).await?;
        let sql = "INSERT INTO order_items (order_id, product_id, quantity, price_cents) \
                   SELECT $1, * FROM unnest($2::bigint[], $3::bigint[], $4::bigint[])";
        let insert = sqlx::query(sql)
            .bind(order.id)
            .bind(items.iter().map(|item| item.product_id).collect::<Vec<_>>())
            .bind(items.iter().map(|item| item.quantity).collect::<Vec<_>>())
            .bind(prices);
        insert.execute(&mut *transaction).await?;
        transaction.commit().await?;

        self.shipping
            .order_placed(OrderPlaced {
                order_id: order.id,
                country,
            })
            .await;
        Ok(order)
    }

    /// Returns one page of the user's orders, the oldest first. Fails when the database does.
    pub async fn page(user: AuthUser, page: Page) -> Result<Paged<Order>> {
        let pool = self.database.pool();
        let sql = "SELECT id, status, country, shipping_cents, total_cents, tracking_code FROM orders \
                   WHERE user_id = $1 ORDER BY id LIMIT $2 OFFSET $3";
        let select = sqlx::query_as(sql)
            .bind(user.id)
            .bind(page.limit)
            .bind(page.offset());
        let orders = select.fetch_all(pool).await?;
        let count = sqlx::query_scalar("SELECT count(*) FROM orders WHERE user_id = $1");
        Ok(page.of((orders, count.bind(user.id).fetch_one(pool).await?)))
    }

    /// Returns one order with its items. Fails with 404 when the user has no such order.
    pub async fn find_one(user: AuthUser, id: i64) -> Result<OrderDetails> {
        let pool = self.database.pool();
        let sql = "SELECT id, status, country, shipping_cents, total_cents, tracking_code FROM orders \
                   WHERE id = $1 AND user_id = $2";
        let order = sqlx::query_as(sql)
            .bind(id)
            .bind(user.id)
            .fetch_optional(pool)
            .await?;
        let order = order.ok_or_else(|| NotFoundException::new(format!("Order {id} not found")))?;
        let sql = "SELECT product_id, quantity, price_cents FROM order_items WHERE order_id = $1 ORDER BY product_id";
        let items = sqlx::query_as(sql).bind(id).fetch_all(pool).await?;
        Ok(OrderDetails { order, items })
    }

    /// Marks an order as dispatched. An event that comes twice, or for an unknown order, changes nothing. Fails when
    /// the database does.
    pub async fn mark_dispatched(event: &ShipmentDispatched) -> Result<()> {
        let order_id = event.order_id;
        let sql = "UPDATE orders SET status = 'dispatched', tracking_code = $1 WHERE id = $2 AND status = 'placed'";
        let update = sqlx::query(sql).bind(&event.tracking_code).bind(order_id);
        if update.execute(self.database.pool()).await?.rows_affected() == 0 {
            tracing::debug!(order_id, "nothing to dispatch");
        }
        Ok(())
    }
}

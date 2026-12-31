//! Business logic of the orders.

use pravel::prelude::*;
use pravel_orm::{Database, FindOptions, Repository, prelude::*};

use super::{Order, OrderDetails, OrderItem, dto::CreateOrderDto, order, order_item};
use crate::{
    auth::AuthUser,
    common::{Page, Paged},
    database::MainDb,
    messages::{OrderPlaced, QuoteShipping, ShipmentDispatched},
    products::ProductStock,
    shipping::ShippingClient,
};

/// Places, finds and updates orders.
#[injectable]
impl OrdersService {
    fn constructor(
        database: Database<MainDb>,
        orders: Repository<Order, MainDb>,
        lines: Repository<OrderItem, MainDb>,
        stock: ProductStock,
        shipping: ShippingClient,
    );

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

        // Rows are locked in the order of their ids, so that two orders cannot wait for each other.
        items.sort_by_key(|item| item.product_id);
        // An error rolls the transaction back, and so does a request that is given up in the middle.
        let order = self
            .database
            .transaction(async |tx| {
                let stock = self.stock.with_transaction(tx);
                let mut total = Some(shipping_cents);
                let mut lines = Vec::with_capacity(items.len());
                for item in &items {
                    let price = stock.take(item.product_id, item.quantity).await?;
                    let price = price.ok_or_else(|| {
                        let id = item.product_id;
                        ConflictException::new(format!("Product {id} is missing or sold out"))
                    })?;
                    total = total
                        .and_then(|total| price.checked_mul(item.quantity)?.checked_add(total));
                    lines.push((item.product_id, item.quantity, price));
                }
                let total =
                    total.ok_or_else(|| BadRequestException::new("The order is too large"))?;
                let row = order::ActiveModel {
                    user_id: Set(user.id),
                    country: Set(country.clone()),
                    shipping_cents: Set(shipping_cents),
                    total_cents: Set(total),
                    ..Default::default()
                };
                let order = self.orders.with_transaction(tx).insert(row).await?;
                let rows = lines
                    .into_iter()
                    .map(
                        |(product_id, quantity, price_cents)| order_item::ActiveModel {
                            order_id: Set(order.id),
                            product_id: Set(product_id),
                            quantity: Set(quantity),
                            price_cents: Set(price_cents),
                        },
                    );
                self.lines.with_transaction(tx).insert_many(rows).await?;
                Ok(order)
            })
            .await?;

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
        let options = FindOptions::new()
            .filter(order::Column::UserId.eq(user.id))
            .order_by_asc(order::Column::Id)
            .skip(page.offset())
            .take(page.size());
        Ok(page.of(self.orders.find_and_count(options).await?))
    }

    /// Returns one order with its items. Fails with 404 when the user has no such order.
    pub async fn find_one(user: AuthUser, id: i64) -> Result<OrderDetails> {
        let own = Condition::all()
            .add(order::Column::Id.eq(id))
            .add(order::Column::UserId.eq(user.id));
        let order = self.orders.find_one_by(own).await?;
        let order = order.ok_or_else(|| NotFoundException::new(format!("Order {id} not found")))?;
        let options = FindOptions::new()
            .filter(order_item::Column::OrderId.eq(id))
            .order_by_asc(order_item::Column::ProductId);
        let items = self.lines.find_with(options).await?;
        Ok(OrderDetails { order, items })
    }

    /// Marks an order as dispatched. An event that comes twice, or for an unknown order, changes nothing. Fails when
    /// the database does.
    pub async fn mark_dispatched(event: &ShipmentDispatched) -> Result<()> {
        let order_id = event.order_id;
        // One `UPDATE` checks the status and changes it, so that only the first event counts.
        let waiting = Condition::all()
            .add(order::Column::Id.eq(order_id))
            .add(order::Column::Status.eq("placed"));
        let change = order::ActiveModel {
            status: Set("dispatched".to_owned()),
            tracking_code: Set(Some(event.tracking_code.clone())),
            ..Default::default()
        };
        if self.orders.update_by(waiting, change).await? == 0 {
            tracing::debug!(order_id, "nothing to dispatch");
        }
        Ok(())
    }
}

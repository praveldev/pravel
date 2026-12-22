//! The routes of the orders, and the event of the warehouse.

use pravel::prelude::*;
use pravel_auth::current_user;

use super::{Order, OrderDetails, OrdersService, dto::CreateOrderDto};
use crate::{
    auth::AuthUser,
    common::{Page, Paged},
    messages::{SHIPMENT_DISPATCHED, ShipmentDispatched},
};

/// Serves `/orders`, and the event that reports a dispatched shipment.
#[controller("orders")]
impl OrdersController {
    fn constructor(orders: OrdersService);

    /// Places an order for the caller. Fails when the body is invalid, a product is missing or sold out, or
    /// shipping cannot be quoted.
    #[post]
    pub async fn create(#[current_user] user: AuthUser, dto: CreateOrderDto) -> Result<Order> {
        self.orders.place(user, dto).await
    }

    /// Returns one page of the caller's orders. Fails with 400 when the page is invalid.
    #[get]
    pub async fn find_all(#[current_user] user: AuthUser, page: Page) -> Result<Paged<Order>> {
        self.orders.page(user, page).await
    }

    /// Returns one order of the caller. Fails with 404 when there is none, or when it belongs to someone else.
    #[get(":id")]
    pub async fn find_one(#[current_user] user: AuthUser, id: i64) -> Result<OrderDetails> {
        self.orders.find_one(user, id).await
    }

    /// Notes that an order has left the warehouse. Fails when the database does; the failure is only logged.
    #[event_pattern(SHIPMENT_DISPATCHED)]
    pub async fn dispatched(#[payload] event: ShipmentDispatched) -> Result<()> {
        self.orders.mark_dispatched(&event).await
    }
}

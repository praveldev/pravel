//! The orders feature.

mod order_created_listener;
mod orders_controller;
mod orders_module;

pub use self::{
    order_created_listener::{OrderCreated, OrderCreatedListener},
    orders_controller::OrdersController,
    orders_module::OrdersModule,
};

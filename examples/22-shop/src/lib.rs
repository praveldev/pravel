//! A small shop on pravel: accounts, products and orders in PostgreSQL, and a second service that ships them.

pub mod api;
pub mod app_module;
pub mod auth;
pub mod common;
pub mod config;
pub mod database;
pub mod fulfilment;
pub mod health;
pub mod logging;
pub mod messages;
pub mod orders;
pub mod products;
pub mod shipping;
pub mod users;

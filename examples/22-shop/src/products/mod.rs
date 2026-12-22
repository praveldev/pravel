//! What the shop sells.

pub mod dto;
pub mod product_repository;
pub mod products_controller;
pub mod products_module;
pub mod products_service;

pub use self::{
    product_repository::{PgProductRepository, Product, ProductRepository},
    products_controller::ProductsController,
    products_module::ProductsModule,
    products_service::ProductsService,
};

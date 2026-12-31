//! What the shop sells.

pub mod dto;
pub mod product_entity;
pub mod product_repository;
pub mod product_stock;
pub mod products_controller;
pub mod products_module;
pub mod products_service;

pub use self::{
    product_entity::{Product, product},
    product_repository::ProductRepository,
    product_stock::ProductStock,
    products_controller::ProductsController,
    products_module::ProductsModule,
    products_service::ProductsService,
};

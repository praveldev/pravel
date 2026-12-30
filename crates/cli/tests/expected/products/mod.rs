//! The products feature. This file lists the files of the folder and exports their types, like an `index.ts`.

pub mod dto;
pub mod product_entity;
pub mod products_controller;
pub mod products_module;
pub mod products_service;

pub use self::dto::{CreateProductDto, FindProductsDto, ProductsPage, UpdateProductDto};
pub use self::product_entity::{Product, product};
pub use self::products_controller::ProductsController;
pub use self::products_module::ProductsModule;
pub use self::products_service::ProductsService;

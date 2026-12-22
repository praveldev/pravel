//! The items feature.

mod items_controller;
mod items_module;
mod items_service;

pub use self::{
    items_controller::ItemsController, items_module::ItemsModule, items_service::ItemsService,
};

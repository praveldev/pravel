//! The second service: it prices shipments and sends them on their way. It has no database.

pub mod fulfilment_config;
pub mod fulfilment_controller;
pub mod fulfilment_module;
pub mod fulfilment_service;

pub use self::{
    fulfilment_config::FulfilmentConfig,
    fulfilment_controller::FulfilmentController,
    fulfilment_module::{FulfilmentModule, Shop},
    fulfilment_service::FulfilmentService,
};

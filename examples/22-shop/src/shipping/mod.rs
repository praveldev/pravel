//! The way to the fulfilment service.

pub mod shipping_client;
pub mod shipping_module;

pub use self::{
    shipping_client::{Fulfilment, ShippingClient},
    shipping_module::ShippingModule,
};

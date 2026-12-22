//! The HTTP gateway: what a NestJS project would keep in `src/gateway/`.

pub mod client_error_filter;
pub mod gateway_controller;
pub mod gateway_module;
pub mod math_client;

pub use client_error_filter::ClientErrorFilter;
pub use gateway_controller::GatewayController;
pub use gateway_module::GatewayModule;
pub use math_client::{Math, math_client};

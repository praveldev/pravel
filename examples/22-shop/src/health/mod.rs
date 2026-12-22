//! Tells a load balancer whether the shop works.

pub mod health_controller;
pub mod health_module;

pub use self::{health_controller::HealthController, health_module::HealthModule};

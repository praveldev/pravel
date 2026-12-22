//! The math service: what a NestJS project would keep in `src/math/`.

pub mod dto;
pub mod history;
pub mod math_controller;
pub mod math_module;
pub mod math_service;

pub use dto::{Calculation, DivideDto};
pub use history::History;
pub use math_controller::MathController;
pub use math_module::MathModule;
pub use math_service::MathService;

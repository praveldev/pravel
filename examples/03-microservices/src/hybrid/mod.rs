//! The hybrid application: HTTP and messages from one process, sharing the providers of the math module.

pub mod hybrid_module;
pub mod math_http_controller;

pub use hybrid_module::HybridModule;
pub use math_http_controller::MathHttpController;

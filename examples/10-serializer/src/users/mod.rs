//! The users feature.

pub mod user_entity;
mod users_controller;
mod users_module;

pub use self::{users_controller::UsersController, users_module::UsersModule};

//! Registration, login, and who the caller is. The guards are those of `pravel-auth`.

pub mod auth_controller;
pub mod auth_module;
pub mod auth_service;
pub mod dto;
pub mod jwt_strategy;

pub use self::{
    auth_controller::AuthController,
    auth_module::AuthModule,
    auth_service::{AccessToken, AuthService},
    jwt_strategy::{AuthUser, Claims, Jwt, JwtStrategy},
};

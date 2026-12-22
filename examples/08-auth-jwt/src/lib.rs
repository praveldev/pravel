//! Login with a JWT and a guard for every route.
//!
//! The code lives in a library, so that both `main.rs` and the tests can use it.

pub mod app_module;
pub mod auth;
pub mod users;

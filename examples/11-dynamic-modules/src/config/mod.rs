//! A library module: it knows nothing about the application that configures it.

mod config_module;
mod config_service;

pub use self::{
    config_module::{ConfigModule, ConfigOptions},
    config_service::ConfigService,
};

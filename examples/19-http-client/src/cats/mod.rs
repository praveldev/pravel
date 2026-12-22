//! The cats feature.

mod cats_controller;
mod cats_module;
mod cats_service;

pub use self::{
    cats_controller::{CatsController, UpstreamController},
    cats_module::CatsModule,
    cats_service::{CatApi, CatsService},
};

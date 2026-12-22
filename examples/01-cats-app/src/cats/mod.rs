//! The cats feature. This file lists the files of the folder and exports their types, like an `index.ts`.

pub mod cats_controller;
pub mod cats_module;
pub mod cats_service;
pub mod dto;
pub mod guards;

pub use self::{
    cats_controller::CatsController, cats_module::CatsModule, cats_service::CatsService,
};

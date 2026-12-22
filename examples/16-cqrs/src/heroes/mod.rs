//! The heroes feature, as in the CQRS example of NestJS: killing a dragon drops an item for the hero.

mod heroes_controller;
mod heroes_handlers;
mod heroes_module;
mod heroes_repository;
pub mod messages;

pub use self::{
    heroes_controller::HeroesController, heroes_handlers::HeroesHandlers,
    heroes_module::HeroesModule, heroes_repository::HeroesRepository,
};

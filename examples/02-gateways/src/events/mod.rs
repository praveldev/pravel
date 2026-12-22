//! The events feature.

mod events_controller;
mod events_gateway;
mod events_module;

pub use self::{
    events_controller::PageController, events_gateway::EventsGateway, events_module::EventsModule,
};

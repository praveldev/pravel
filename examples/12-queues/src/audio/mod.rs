//! The audio feature.

mod audio_controller;
mod audio_module;
mod audio_processor;

pub use self::{
    audio_controller::AudioController,
    audio_module::{AppQueue, AudioModule},
    audio_processor::{AudioProcessor, Transcode},
};

//! Root module.

use pravel::prelude::*;

use crate::audio::AudioModule;

/// Root module.
#[module(imports = [AudioModule])]
pub struct AppModule;

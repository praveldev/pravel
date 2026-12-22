//! The module of the math service.

use pravel::prelude::*;

use super::{History, MathController, MathService};

/// Owns the controller and its providers. It exports them, so that the hybrid application can use them for HTTP.
#[module(
    controllers = [MathController],
    providers = [MathService, History],
    exports = [MathService, History],
)]
pub struct MathModule;

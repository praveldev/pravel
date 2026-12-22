//! The root module of the hybrid application.

use pravel::prelude::*;

use super::MathHttpController;
use crate::math::{History, MathModule};

/// Imports the math module, which brings the message handlers, and adds HTTP routes that use its providers.
/// It exports the history, so that `app.get::<History>()` can read it.
#[module(
    imports = [MathModule],
    controllers = [MathHttpController],
    exports = [History],
)]
pub struct HybridModule;

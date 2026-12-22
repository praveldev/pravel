//! The module of the gateway.

use pravel::prelude::*;

use super::{GatewayController, Math, math_client};
use crate::config::Config;

/// Owns the controller and the client of the math service.
///
/// The client is an ordinary provider: pravel has no `ClientsModule`. Being a provider, it closes in
/// `on_application_shutdown`, after running requests have finished.
#[module(
    controllers = [GatewayController],
    providers = [
        { provide: Config, use_value: Config::from_env()? },
        {
            provide: ClientProxy<Math>,
            use_factory: math_client,
            inject: [Config],
        },
    ],
)]
pub struct GatewayModule;

//! The client of the math service.

use pravel::prelude::*;

use crate::config::Config;

/// Names the client of the math service. It replaces the token `'MATH'` of `ClientsModule.register`: the controller
/// asks for `Arc<ClientProxy<Math>>`, and a second service would get a second empty enum.
pub enum Math {}

/// Creates the client from the settings. It connects on first use, so the gateway starts even when the service is down.
pub async fn math_client(config: Arc<Config>) -> Result<ClientProxy<Math>> {
    let transport = TcpClient::new(config.service_host.clone(), config.service_port);
    Ok(ClientProxy::new(transport))
}

//! The gateway: the messages of the NestJS sample, `events` and `identity`.

use pravel::prelude::*;
use pravel_websockets::{WsClient, gateway};

/// Answers messages of `/ws`.
#[gateway]
impl EventsGateway {
    /// Sends three `events` frames, with 1, 2 and 3, to the client that asked. Fails when it cannot be written.
    #[subscribe_message("events")]
    async fn events(client: WsClient) -> Result<()> {
        for number in 1..=3 {
            client.emit("events", number).await?;
        }
        Ok(())
    }

    /// Returns the number that it received. The reply is the bare value.
    #[subscribe_message("identity")]
    async fn identity(data: i64) -> i64 {
        data
    }
}

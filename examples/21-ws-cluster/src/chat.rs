//! The chat gateway: one room per topic, and a message to a room reaches its members on every node.

use pravel::prelude::*;
use pravel_websockets::{WebSocketModule, WsClient, WsException, WsResponse, WsServer, gateway};
use serde::{Deserialize, Serialize};

/// The data of the `say` message, and of the `said` event that every member of the room receives.
#[derive(Serialize, Deserialize)]
pub struct Say {
    /// The room that the text is for.
    pub room: String,
    /// What is said.
    pub text: String,
    /// Who says it. The server fills it in, so a client cannot speak in the name of another.
    #[serde(default)]
    pub from: String,
}

/// The gateway. `server` is how a handler reaches clients other than the one that wrote.
#[gateway]
impl ChatGateway {
    fn constructor(server: WsServer);

    /// Names the user from the `name` of the query string and puts the client in the room `lobby`. A real
    /// application checks a token here and refuses the client when it fails: the error closes the connection.
    #[handle_connection]
    async fn on_connect(client: WsClient) -> Result<()> {
        let query = client.handshake().uri.query().unwrap_or_default();
        let name = query.strip_prefix("name=").filter(|name| !name.is_empty());
        let name = name.ok_or_else(|| WsException::new("connect with ?name=<your name>"))?;
        client.set_identity(name).await?;
        client.join("lobby");
        Ok(())
    }

    /// Puts the client in a room.
    #[subscribe_message("join")]
    async fn join(client: WsClient, room: String) -> WsResponse<String> {
        client.join(room.as_str());
        WsResponse::new("joined", room)
    }

    /// Sends the text to every member of the room, on this node and the others, except the sender.
    #[subscribe_message("say")]
    async fn say(client: WsClient, mut say: Say) -> Result<()> {
        say.from = client
            .identity()
            .map(|name| name.to_string())
            .unwrap_or_default();
        let room = say.room.as_str();
        self.server
            .to(room)
            .except_client(client.id())
            .emit("said", &say)
            .await
    }
}

/// The application: the module of the server and the gateway.
#[module(imports = [WebSocketModule], controllers = [ChatGateway], exports = [WsServer])]
pub struct ChatModule;

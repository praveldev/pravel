//! Two nodes in one process, joined by a broker and a store in memory, called over real sockets as a page would.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use pravel::prelude::{Value, json};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use ws_cluster::node::{Link, serve};

/// A client socket, as `tokio-tungstenite` opens it.
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Starts a node on a free port with `link`, waits until it has subscribed to the broker, and returns its port.
async fn node(link: &Link) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, link.clone()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    port
}

/// Reads the next JSON frame, skipping pings. Returns `None` when the socket ended.
async fn next(socket: &mut Socket) -> Option<Value> {
    loop {
        match timeout(Duration::from_secs(10), socket.next())
            .await
            .unwrap()?
        {
            Ok(Message::Text(text)) => return pravel::serde_json::from_str(text.as_str()).ok(),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

/// Sends `{ "event": event, "data": data }`.
async fn send(socket: &mut Socket, event: &str, data: Value) {
    let frame = json!({ "event": event, "data": data }).to_string();
    socket.send(Message::text(frame)).await.unwrap();
}

/// Opens a socket as `name`, sends the first frame of recovery with `token` and `offset` (JSON `null` the first time),
/// and returns the socket with the `data` of the `pravel:session` frame.
async fn open(port: u16, name: &str, token: Value, offset: Value) -> (Socket, Value) {
    let url = format!("ws://127.0.0.1:{port}/ws?name={name}");
    let mut socket = connect_async(url).await.unwrap().0;
    send(
        &mut socket,
        "pravel:recover",
        json!({ "token": token, "offset": offset }),
    )
    .await;
    let session = next(&mut socket).await.unwrap();
    assert_eq!(session["event"], "pravel:session");
    (socket, session["data"].clone())
}

/// A message said on one node reaches the member of the room that is connected to the other node.
#[tokio::test]
async fn a_message_reaches_the_other_node() {
    let link = Link::memory();
    let (first, second) = (node(&link).await, node(&link).await);
    let (mut ann, _) = open(first, "ann", Value::Null, Value::Null).await;
    let (mut bob, _) = open(second, "bob", Value::Null, Value::Null).await;
    send(&mut bob, "say", json!({ "room": "lobby", "text": "hi" })).await;
    let said = next(&mut ann).await.unwrap();
    assert_eq!(said["event"], "said");
    assert_eq!(said["data"]["from"], "bob");
}

/// A client that loses its connection comes back to the other node with its id and the message it missed.
#[tokio::test]
async fn a_client_recovers_on_the_other_node() {
    let link = Link::memory();
    let (first, second) = (node(&link).await, node(&link).await);
    let (mut ann, session) = open(first, "ann", Value::Null, Value::Null).await;
    let (mut bob, _) = open(second, "bob", Value::Null, Value::Null).await;
    send(&mut bob, "say", json!({ "room": "lobby", "text": "one" })).await;
    let offset = next(&mut ann).await.unwrap()["offset"].clone();
    drop(ann);
    send(&mut bob, "say", json!({ "room": "lobby", "text": "two" })).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (mut ann, again) = open(second, "ann", session["token"].clone(), offset).await;
    assert_eq!(
        (&again["recovered"], &again["id"]),
        (&json!(true), &session["id"])
    );
    assert_eq!(next(&mut ann).await.unwrap()["data"]["text"], "two");
}

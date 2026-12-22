//! Root module and the routes.

use std::time::Duration;

use futures_util::stream::{self, Stream};
use pravel::prelude::*;
use pravel::{HeaderValue, MessageEvent, StreamableFile};
use serde_json::json;

/// An event every second, without end (`interval(1000).pipe(map(..))`).
fn every_second() -> impl Stream<Item = Result<MessageEvent>> {
    let ticker = tokio::time::interval(Duration::from_secs(1));
    stream::unfold(ticker, |mut ticker| async move {
        ticker.tick().await;
        Some((MessageEvent::new(json!({ "hello": "world" })), ticker))
    })
}

/// Serves the page and the stream.
#[controller("")]
impl AppController {
    /// Returns the page that reads the stream with `EventSource`.
    #[get]
    pub fn index() -> StreamableFile {
        StreamableFile::new(include_str!("../public/index.html"))
            .content_type(HeaderValue::from_static("text/html; charset=utf-8"))
    }

    /// Streams the events until the client leaves. Fails when the first event cannot be made.
    #[sse("sse")]
    pub async fn sse() -> Result<Reply> {
        Reply::sse(every_second()).await
    }
}

/// Root module.
#[module(controllers = [AppController])]
pub struct AppModule;

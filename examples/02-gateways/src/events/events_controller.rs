//! The page that opens the socket.

use pravel::prelude::*;
use pravel::{HeaderValue, StreamableFile};

/// Serves the page at `/`.
#[controller("")]
impl PageController {
    /// Returns the HTML page. Being served by the same server, it has the origin that the gateway accepts.
    #[get]
    pub fn index() -> StreamableFile {
        StreamableFile::new(include_str!("../../public/index.html"))
            .content_type(HeaderValue::from_static("text/html; charset=utf-8"))
    }
}

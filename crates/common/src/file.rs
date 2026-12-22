//! Files and byte streams sent as the response.

use std::{
    io::{self, Seek},
    pin::Pin,
    task::{Context, Poll},
};

use bytes::Bytes;
use http::{
    HeaderValue,
    header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE},
};
use http_body::{Frame, SizeHint};
use tokio::io::{AsyncRead, ReadBuf};

use crate::{Body, HttpResponse, IntoReply, Reply, Result};

/// Size of the chunks read from a file.
const CHUNK_SIZE: usize = 64 * 1024;

/// A file or byte stream sent as the response (`StreamableFile`). A handler returns it like any value.
///
/// Interceptors still run and may add headers with [`Reply::with_header`]. The status is the route's.
pub struct StreamableFile {
    body: Body,
    content_type: Option<HeaderValue>,
    disposition: Option<HeaderValue>,
    length: Option<u64>,
}

impl StreamableFile {
    /// Wraps a body: bytes or a stream (`new StreamableFile(buffer)`). The length of a body made of bytes is known;
    /// for a stream, set it with [`StreamableFile::length`] or leave it to the server.
    pub fn new(body: impl Into<Body>) -> Self {
        let body = body.into();
        let length = http_body::Body::size_hint(&body).exact();
        Self::from_parts(body, length)
    }

    /// Streams an open file from its current position in chunks of 64 KiB, with the length of what is left when it
    /// is known (`new StreamableFile(createReadStream(..))`). A file whose length or position cannot be read is
    /// sent without `Content-Length`.
    pub async fn from_file(file: tokio::fs::File) -> Self {
        let (file, length) = match file.try_into_std() {
            Ok(mut std) => {
                let length = std.metadata().map(|metadata| metadata.len());
                let left =
                    length.and_then(|length| Ok(length.saturating_sub(std.stream_position()?)));
                (tokio::fs::File::from_std(std), left.ok())
            }
            // A file with an operation still running: only its whole size is known.
            Err(file) => (file, None),
        };
        let buffer = vec![0; CHUNK_SIZE];
        let body = Body::new(FileBody {
            file,
            remaining: length,
            buffer,
        });
        Self::from_parts(body, length)
    }

    /// Creates the file with no header chosen yet.
    fn from_parts(body: Body, length: Option<u64>) -> Self {
        Self {
            body,
            content_type: None,
            disposition: None,
            length,
        }
    }

    /// Sets `Content-Type` (`type`). The default is `application/octet-stream`.
    pub fn content_type(self, value: HeaderValue) -> Self {
        Self {
            content_type: Some(value),
            ..self
        }
    }

    /// Sets `Content-Disposition` (`disposition`), such as `attachment; filename="cats.csv"`.
    pub fn disposition(self, value: HeaderValue) -> Self {
        Self {
            disposition: Some(value),
            ..self
        }
    }

    /// Sets `Content-Length` (`length`).
    pub fn length(self, bytes: u64) -> Self {
        Self {
            length: Some(bytes),
            ..self
        }
    }
}

impl IntoReply for StreamableFile {
    /// Builds a complete response with the headers that were set. The status is left to the route. Never fails.
    fn into_reply(self) -> Result<Reply> {
        let mut response = HttpResponse::new(self.body);
        let headers = response.headers_mut();
        headers.insert(
            CONTENT_TYPE,
            self.content_type
                .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream")),
        );
        if let Some(disposition) = self.disposition {
            headers.insert(CONTENT_DISPOSITION, disposition);
        }
        if let Some(length) = self.length {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(length));
        }
        Ok(Reply::http_with_route_status(response))
    }
}

/// The content of a file, read in chunks.
struct FileBody {
    file: tokio::fs::File,
    /// Bytes still expected, when the length of the file is known.
    remaining: Option<u64>,
    /// Space for the next chunk, reused between reads.
    buffer: Vec<u8>,
}

impl http_body::Body for FileBody {
    type Data = Bytes;
    type Error = io::Error;

    /// Reads the next chunk of the file. The body ends at the end of the file.
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let this = &mut *self;
        let mut read_buf = ReadBuf::new(&mut this.buffer);
        match Pin::new(&mut this.file).poll_read(cx, &mut read_buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Some(Err(error))),
            Poll::Ready(Ok(())) => {
                let chunk = read_buf.filled();
                if chunk.is_empty() {
                    return Poll::Ready(None);
                }
                let chunk = Bytes::copy_from_slice(chunk);
                this.remaining = this
                    .remaining
                    .map(|left| left.saturating_sub(chunk.len() as u64));
                Poll::Ready(Some(Ok(Frame::data(chunk))))
            }
        }
    }

    /// Reports the bytes that are left, exactly when the length of the file is known.
    fn size_hint(&self) -> SizeHint {
        self.remaining
            .map_or_else(SizeHint::new, SizeHint::with_exact)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use http_body_util::BodyExt;

    use super::*;

    /// Source of unique file names.
    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    /// Writes `content` to a new temporary file and returns its path.
    fn temp_file(content: &[u8]) -> PathBuf {
        let name = format!(
            "{}-common-{}-{}.bin",
            crate::NAMESPACE,
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    /// Converts a file into its response, keeping the explicit status of the reply.
    fn respond(file: StreamableFile) -> (Option<http::StatusCode>, HttpResponse) {
        let reply = file.into_reply().unwrap();
        let status = reply.status();
        (status, reply.into_http(http::StatusCode::CREATED).unwrap())
    }

    /// SS5-a: a 200 KiB file is streamed whole, with its length and the default type; the route's status stays.
    #[tokio::test]
    async fn ss5_a_file_is_streamed_with_its_length() {
        let content: Vec<u8> = (0..204_800_u32).map(|n| (n % 251) as u8).collect();
        let path = temp_file(&content);
        let file = tokio::fs::File::open(&path).await.unwrap();
        let (status, response) = respond(StreamableFile::from_file(file).await);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(status, None);
        assert_eq!(response.status(), 201);
        assert_eq!(response.headers()[CONTENT_LENGTH], "204800");
        assert_eq!(response.headers()[CONTENT_TYPE], "application/octet-stream");
        let exact = http_body::Body::size_hint(response.body()).exact();
        assert_eq!(exact, Some(204_800));
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes.as_ref(), content.as_slice());
    }

    /// SS5-d: a file that was read in part is sent from its position, with the length of the rest.
    #[tokio::test]
    async fn ss5_d_a_file_is_sent_from_its_position() {
        use std::io::Read;

        let path = temp_file(b"0123456789");
        let mut file = std::fs::File::open(&path).unwrap();
        file.read_exact(&mut [0; 4]).unwrap();
        let file = tokio::fs::File::from_std(file);
        let (_, response) = respond(StreamableFile::from_file(file).await);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(response.headers()[CONTENT_LENGTH], "6");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes.as_ref(), b"456789");
    }

    /// SS5-b: the type, the disposition and the length that were set are the ones sent.
    #[tokio::test]
    async fn ss5_b_headers_can_be_set() {
        let file = StreamableFile::new("a,b\n")
            .content_type(HeaderValue::from_static("text/csv"))
            .disposition(HeaderValue::from_static("attachment; filename=\"a.csv\""));
        let (_, response) = respond(file);
        assert_eq!(response.headers()[CONTENT_TYPE], "text/csv");
        assert_eq!(
            response.headers()[CONTENT_DISPOSITION],
            "attachment; filename=\"a.csv\""
        );
        // Bytes know their length.
        assert_eq!(response.headers()[CONTENT_LENGTH], "4");
        let (_, sized) = respond(StreamableFile::new(Body::new(Never)).length(9));
        assert_eq!(sized.headers()[CONTENT_LENGTH], "9");
        let (_, unknown) = respond(StreamableFile::new(Body::new(Never)));
        assert!(!unknown.headers().contains_key(CONTENT_LENGTH));
    }

    /// A body without content and without a known length.
    struct Never;

    impl http_body::Body for Never {
        type Data = Bytes;
        type Error = io::Error;

        /// Ends at once.
        fn poll_frame(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
            Poll::Ready(None)
        }

        /// Reports an unknown length.
        fn size_hint(&self) -> SizeHint {
            SizeHint::new()
        }
    }
}

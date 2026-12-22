//! The body of a request or a response.

use std::{
    error::Error,
    fmt,
    pin::Pin,
    task::{Context, Poll},
};

use bytes::Bytes;
use http_body::Frame;
use http_body_util::{BodyExt, Empty, Full, combinators::UnsyncBoxBody};

/// A request or response body, possibly a stream.
///
/// This type belongs to pravel, so a new major version of the body library does not change the API. The trait
/// [`http_body::Body`] is implemented, which is how handlers and adapters read and write the content.
pub struct Body(UnsyncBoxBody<Bytes, Box<dyn Error + Send + Sync>>);

impl Body {
    /// Wraps any body, for example a stream or the body of a server library.
    pub fn new<B>(body: B) -> Self
    where
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<Box<dyn Error + Send + Sync>>,
    {
        Self(body.map_err(Into::into).boxed_unsync())
    }

    /// Creates a body without content.
    pub fn empty() -> Self {
        Self::new(Empty::new())
    }
}

impl Default for Body {
    /// Returns an empty body.
    fn default() -> Self {
        Self::empty()
    }
}

impl fmt::Debug for Body {
    /// Writes the type name only: a stream cannot be shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Body").finish_non_exhaustive()
    }
}

impl From<Bytes> for Body {
    /// Creates a body of one chunk.
    fn from(bytes: Bytes) -> Self {
        Self::new(Full::new(bytes))
    }
}

impl From<Vec<u8>> for Body {
    /// Creates a body of one chunk.
    fn from(bytes: Vec<u8>) -> Self {
        Self::from(Bytes::from(bytes))
    }
}

impl From<String> for Body {
    /// Creates a body of one chunk.
    fn from(text: String) -> Self {
        Self::from(Bytes::from(text))
    }
}

impl From<&'static str> for Body {
    /// Creates a body of one chunk.
    fn from(text: &'static str) -> Self {
        Self::from(Bytes::from_static(text.as_bytes()))
    }
}

impl http_body::Body for Body {
    type Data = Bytes;
    type Error = Box<dyn Error + Send + Sync>;

    /// Polls the wrapped body.
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        Pin::new(&mut self.0).poll_frame(cx)
    }

    /// Asks the wrapped body.
    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    /// Asks the wrapped body.
    fn size_hint(&self) -> http_body::SizeHint {
        self.0.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use http_body::Body as _;

    use super::*;
    use crate::test_util::run;

    /// Reads a whole body.
    fn collect(body: Body) -> Bytes {
        run(body.collect()).map_or_else(|_| Bytes::new(), |collected| collected.to_bytes())
    }

    /// Every `From` conversion makes one chunk with the same content.
    #[test]
    fn conversions_keep_the_content() {
        let bodies = [
            Body::from("abc"),
            Body::from(String::from("abc")),
            Body::from(vec![b'a', b'b', b'c']),
            Body::from(Bytes::from_static(b"abc")),
        ];
        for body in bodies {
            assert_eq!(body.size_hint().exact(), Some(3));
            assert_eq!(collect(body), "abc");
        }
    }

    /// An empty body, also the default one, has no content and is at its end.
    #[test]
    fn empty_bodies_have_no_content() {
        for body in [Body::empty(), Body::default()] {
            assert!(body.is_end_stream());
            assert!(collect(body).is_empty());
        }
    }
}

//! Handler results before they are written to a transport.

use std::{error::Error, fmt};

use http::{
    HeaderMap, HeaderName, HeaderValue, StatusCode,
    header::{CONTENT_LENGTH, CONTENT_TYPE},
};
use serde::Serialize;
use serde_json::Value;

use crate::{Body, HttpResponse, Result};

/// Result of a handler, interceptor or filter, before it is written to a transport.
///
/// It has no direct NestJS counterpart: it holds what a handler returned plus the status and headers set so far.
pub struct Reply {
    body: ReplyBody,
    status: Option<StatusCode>,
    /// Headers of a data reply. A complete response keeps its own.
    headers: HeaderMap,
}

/// Content of a reply.
enum ReplyBody {
    /// A value serialized when the reply is written.
    Data(Box<dyn ReplyData>),
    /// A complete response, possibly a stream.
    Http(HttpResponse),
}

/// Object-safe view of a serializable value.
trait ReplyData: Send {
    /// Serializes the value to JSON text.
    fn to_json_bytes(&self) -> serde_json::Result<Vec<u8>>;
    /// Serializes the value to a JSON tree.
    fn to_value(&self) -> serde_json::Result<Value>;
}

impl<T: Serialize + Send> ReplyData for T {
    /// Serializes with `serde_json`.
    fn to_json_bytes(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec(self)
    }

    /// Serializes with `serde_json`.
    fn to_value(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }
}

/// The data of a complete response was requested.
#[derive(Debug)]
struct NoReplyData;

impl fmt::Display for NoReplyData {
    /// Describes the mistake.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the reply wraps a complete HTTP response and has no data")
    }
}

impl Error for NoReplyData {}

impl Reply {
    /// Wraps a serializable value. Serialization happens after the interceptors have run.
    pub fn data<T: Serialize + Send + 'static>(value: T) -> Self {
        Self {
            body: ReplyBody::Data(Box::new(value)),
            status: None,
            headers: HeaderMap::new(),
        }
    }

    /// Wraps a complete HTTP response, which may be a stream (`@Res()` in NestJS). It is sent unchanged,
    /// except for a status or headers set on this reply. Its data cannot be mapped; see [`Reply::is_data`].
    pub fn http(response: HttpResponse) -> Self {
        Self {
            status: Some(response.status()),
            body: ReplyBody::Http(response),
            headers: HeaderMap::new(),
        }
    }

    /// Wraps a complete response whose status is the route's: the status of `response` is not an explicit one, so
    /// `#[http_code]` and the default of the route still apply. Used by pravel types such as `StreamableFile`.
    pub(crate) fn http_with_route_status(response: HttpResponse) -> Self {
        Self {
            status: None,
            body: ReplyBody::Http(response),
            headers: HeaderMap::new(),
        }
    }

    /// Creates a reply with no body.
    pub fn empty() -> Self {
        Self::data(())
    }

    /// Sets the status, overriding the route default.
    pub fn with_status(self, status: StatusCode) -> Self {
        Self {
            status: Some(status),
            ..self
        }
    }

    /// Sets a response header, replacing all its existing values (`res.setHeader`).
    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers_mut().insert(name, value);
        self
    }

    /// Adds a response header, keeping its existing values (`res.append`). Use it for `Set-Cookie`.
    pub fn append_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers_mut().append(name, value);
        self
    }

    /// Returns the headers that will be sent: those of the complete response, or of this reply.
    fn headers_mut(&mut self) -> &mut HeaderMap {
        match &mut self.body {
            ReplyBody::Http(response) => response.headers_mut(),
            ReplyBody::Data(_) => &mut self.headers,
        }
    }

    /// Reports whether the reply holds data, so that [`Reply::map_data`] and [`Reply::into_value`] apply.
    /// It is `false` for a complete response created with [`Reply::http`].
    pub fn is_data(&self) -> bool {
        matches!(self.body, ReplyBody::Data(_))
    }

    /// Returns the headers set so far: those of the complete response, or of this reply (`res.getHeaders`).
    pub fn headers(&self) -> &HeaderMap {
        match &self.body {
            ReplyBody::Http(response) => response.headers(),
            ReplyBody::Data(_) => &self.headers,
        }
    }

    /// Returns the explicit status, if any. A complete response made with [`Reply::http`] always has one: its own.
    pub fn status(&self) -> Option<StatusCode> {
        self.status
    }

    /// Replaces the data, keeping status and headers (`map()` in a NestJS interceptor).
    /// Fails when the data cannot be serialized or the reply wraps a complete response.
    pub fn map_data<T: Serialize + Send + 'static>(
        self,
        f: impl FnOnce(Value) -> T,
    ) -> Result<Reply> {
        let Self {
            body,
            status,
            headers,
        } = self;
        Ok(Self {
            body: ReplyBody::Data(Box::new(f(body.into_value()?))),
            status,
            headers,
        })
    }

    /// Converts the data to JSON. Fails like [`Reply::map_data`].
    pub fn into_value(self) -> Result<Value> {
        self.body.into_value()
    }

    /// Writes the reply as HTTP, using `default_status` when none was set. Fails when serialization fails.
    ///
    /// Data follows Express: objects and arrays are JSON, `null` is an empty body, and other values are
    /// sent as text. Data with status 204, 205 or 304 has no body, no `Content-Type` and no `Content-Length`.
    pub fn into_http(self, default_status: StatusCode) -> Result<HttpResponse> {
        let status = self.status.unwrap_or(default_status);
        let mut response = match self.body {
            ReplyBody::Http(response) => response,
            ReplyBody::Data(data) => data_response(data.to_json_bytes()?, status, self.headers)?,
        };
        *response.status_mut() = status;
        Ok(response)
    }
}

impl fmt::Debug for Reply {
    /// Shows status and headers; the body is not serialized for this.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("headers", self.headers())
            .finish_non_exhaustive()
    }
}

impl ReplyBody {
    /// Converts data to JSON. Fails for a complete response or when serialization fails.
    fn into_value(self) -> Result<Value> {
        match self {
            Self::Data(data) => Ok(data.to_value()?),
            Self::Http(_) => Err(NoReplyData.into()),
        }
    }
}

/// Builds the response for serialized data; its first byte tells the JSON type.
/// Fails when a string cannot be unquoted.
fn data_response(
    json: Vec<u8>,
    status: StatusCode,
    mut headers: HeaderMap,
) -> Result<HttpResponse> {
    let bodyless = [
        StatusCode::NO_CONTENT,
        StatusCode::RESET_CONTENT,
        StatusCode::NOT_MODIFIED,
    ];
    let content = if bodyless.contains(&status) {
        headers.remove(CONTENT_TYPE);
        headers.remove(CONTENT_LENGTH);
        None
    } else {
        match json.first() {
            None | Some(b'n') => None,
            Some(b'{' | b'[') => Some((json, "application/json; charset=utf-8")),
            Some(b'"') => {
                let text: String = serde_json::from_slice(&json)?;
                Some((text.into_bytes(), "text/html; charset=utf-8"))
            }
            Some(_) => Some((json, "text/html; charset=utf-8")),
        }
    };
    let body = match content {
        None => Body::empty(),
        Some((content, content_type)) => {
            headers
                .entry(CONTENT_TYPE)
                .or_insert(HeaderValue::from_static(content_type));
            Body::from(content)
        }
    };
    let mut response = HttpResponse::new(body);
    *response.headers_mut() = headers;
    Ok(response)
}

/// Return types accepted from a handler: every serializable value, and [`Reply`] itself.
pub trait IntoReply {
    /// Converts a handler's return value into a reply. Fails when the value cannot be represented.
    fn into_reply(self) -> Result<Reply>;
}

// Coherence between these two impls relies on `Reply` never implementing `Serialize`.
impl<T: Serialize + Send + 'static> IntoReply for T {
    /// Wraps the value with [`Reply::data`].
    fn into_reply(self) -> Result<Reply> {
        Ok(Reply::data(self))
    }
}

impl IntoReply for Reply {
    /// Returns the reply itself.
    fn into_reply(self) -> Result<Reply> {
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_util::{body, read};

    /// Writes a value with a default status of 200.
    fn write(reply: Reply) -> (u16, Option<String>, String) {
        read(reply.into_http(StatusCode::OK).unwrap())
    }

    /// Each JSON type gets the body and content type Express gives it.
    #[test]
    fn data_follows_express() {
        let json = Some("application/json; charset=utf-8".to_owned());
        let html = Some("text/html; charset=utf-8".to_owned());
        for (value, content_type, text) in [
            (json!({ "a": 1 }), &json, r#"{"a":1}"#),
            (json!([1, 2]), &json, "[1,2]"),
            (json!(null), &None, ""),
            (json!("say \"hi\"\n"), &html, "say \"hi\"\n"),
            (json!(""), &html, ""),
            (json!(1.5), &html, "1.5"),
            (json!(false), &html, "false"),
        ] {
            let written = write(Reply::data(value));
            assert_eq!(written, (200, content_type.clone(), text.to_owned()));
        }
        assert_eq!(write(Reply::empty()), (200, None, String::new()));
        assert_eq!(write(Reply::data(None::<u8>)), (200, None, String::new()));
    }

    /// Explicit status and headers win over the defaults.
    #[test]
    fn explicit_status_and_headers() {
        let reply = Reply::data("a,b")
            .with_status(StatusCode::ACCEPTED)
            .with_header(CONTENT_TYPE, HeaderValue::from_static("text/csv"));
        let expected = (202, Some("text/csv".to_owned()), "a,b".to_owned());
        assert_eq!(write(reply), expected);
    }

    /// Statuses without a body drop the explicit content headers of data, but not those of a complete response.
    #[test]
    fn statuses_without_body() {
        for status in [204, 205, 304] {
            let status = StatusCode::from_u16(status).unwrap();
            let typed = |reply: Reply| {
                let reply = reply.with_status(status);
                reply.with_header(CONTENT_TYPE, HeaderValue::from_static("text/csv"))
            };
            let data = typed(Reply::data("a,b"))
                .with_header(CONTENT_LENGTH, HeaderValue::from_static("3"))
                .into_http(StatusCode::OK)
                .unwrap();
            assert!(!data.headers().contains_key(CONTENT_LENGTH));
            assert_eq!(read(data), (status.as_u16(), None, String::new()));
            let (_, content_type, _) = write(typed(Reply::http(HttpResponse::new(Body::empty()))));
            assert_eq!(content_type.as_deref(), Some("text/csv"));
        }
    }

    /// Appending keeps earlier values and setting replaces them, for data and for complete responses.
    #[test]
    fn repeated_headers() {
        let name = http::header::SET_COOKIE;
        let value = HeaderValue::from_static;
        let cookies = |reply: Reply| {
            let response = reply.into_http(StatusCode::OK).unwrap();
            let values = response.headers().get_all(&name).iter().cloned();
            values.collect::<Vec<_>>()
        };
        for reply in [
            || Reply::data(1),
            || Reply::http(HttpResponse::new(Body::empty())),
        ] {
            let appended = || {
                let first = reply().with_header(name.clone(), value("a=1"));
                first.append_header(name.clone(), value("b=2"))
            };
            assert_eq!(cookies(appended()), ["a=1", "b=2"]);
            let replaced = appended().with_header(name.clone(), value("c=3"));
            assert_eq!(cookies(replaced), ["c=3"]);
        }
    }

    /// The debug output shows the headers that will be sent, for data and for complete responses.
    #[test]
    fn debug_shows_headers() {
        for reply in [
            Reply::data(1),
            Reply::http(HttpResponse::new(Body::empty())),
        ] {
            let reply = reply.with_header(CONTENT_TYPE, HeaderValue::from_static("text/csv"));
            let text = format!("{reply:?}");
            assert!(text.contains("text/csv"), "{text}");
        }
    }

    /// `headers` returns what `with_header` and `append_header` set, for data and for complete responses.
    #[test]
    fn headers_returns_those_set_so_far() {
        for reply in [
            Reply::data(1),
            Reply::http(HttpResponse::new(Body::empty())),
        ] {
            assert!(reply.headers().is_empty());
            let name = http::header::SET_COOKIE;
            let reply = reply
                .append_header(name.clone(), HeaderValue::from_static("a=1"))
                .append_header(name.clone(), HeaderValue::from_static("b=2"));
            assert_eq!(reply.headers().get_all(&name).iter().count(), 2);
        }
    }

    /// Mapping keeps status and headers.
    #[test]
    fn map_data_keeps_the_rest() {
        let reply = Reply::data(1)
            .with_status(StatusCode::CREATED)
            .map_data(|data| json!({ "data": data }))
            .unwrap();
        assert_eq!(reply.status(), Some(StatusCode::CREATED));
        assert_eq!(reply.into_value().unwrap(), json!({ "data": 1 }));
    }

    /// A complete response keeps its status and body, and has no data to map.
    #[test]
    fn complete_response() {
        let response = || {
            http::Response::builder()
                .status(206)
                .body(body("part"))
                .unwrap()
        };
        let expected = (206, None, "part".to_owned());
        assert_eq!(write(Reply::http(response())), expected);
        assert!(!Reply::http(response()).is_data() && Reply::empty().is_data());
        assert!(Reply::http(response()).into_value().is_err());
    }
}

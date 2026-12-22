//! Packets of the NestJS wire format: requests, events, responses and errors.

use std::fmt;

use pravel_common::{ExceptionBody, RpcException};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::ClientError;

/// The longest `id` a packet may carry, in characters (rule WF4).
const MAX_ID_CHARS: usize = 256;

/// Failure to read a packet from the text of a frame.
#[non_exhaustive]
#[derive(Debug)]
pub enum PacketError {
    /// The text is not valid JSON, or nests deeper than the parser allows (128 levels).
    Json(serde_json::Error),
    /// The text is valid JSON but not an object.
    NotAnObject,
}

impl fmt::Display for PacketError {
    /// Describes what is wrong with the packet.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => write!(formatter, "the packet is not valid JSON: {error}"),
            Self::NotAnObject => formatter.write_str("the packet is not a JSON object"),
        }
    }
}

impl std::error::Error for PacketError {
    /// Returns the JSON error, when there is one.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::NotAnObject => None,
        }
    }
}

/// What a received request packet is, judged by its `id` (rules WF3 and WF4).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    /// No `id`, or `"id": null`: an event, which has no answer.
    Event,
    /// A number or a text of at most 256 characters: a request to answer with the same `id`.
    Request,
    /// Any other `id`. Nobody can be answered, so the packet is skipped.
    InvalidId,
}

/// Request or event as NestJS writes it. Transports that talk to NestJS services share it.
///
/// Unknown fields are ignored and missing ones are `null`; `"id": null` counts as absent. Packets of NestJS can gain
/// fields, so the type is `non_exhaustive`: use the constructors.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestPacket {
    /// The pattern as given by the sender: a text, or a JSON value.
    #[serde(default)]
    pub pattern: Value,
    /// The payload.
    #[serde(default)]
    pub data: Value,
    /// Identifies a request; absent for an event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
}

impl RequestPacket {
    /// Creates a request that expects the response `id`.
    pub fn request(pattern: Value, data: Value, id: Value) -> Self {
        Self {
            pattern,
            data,
            id: Some(id),
        }
    }

    /// Creates an event: a packet without an `id`.
    pub fn event(pattern: Value, data: Value) -> Self {
        Self {
            pattern,
            data,
            id: None,
        }
    }

    /// Reads a packet from the text of a frame. Fails when the text is not a JSON object.
    pub fn from_text(text: &str) -> Result<Self, PacketError> {
        from_object_text(text)
    }

    /// Writes the packet as JSON text. Fails only when a value cannot be serialized.
    pub fn to_text(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Tells an event, a request and a packet that cannot be answered apart (rule WF4).
    pub fn kind(&self) -> RequestKind {
        match &self.id {
            None => RequestKind::Event,
            Some(id) if is_valid_id(id) => RequestKind::Request,
            Some(_) => RequestKind::InvalidId,
        }
    }
}

/// Response as NestJS writes it.
///
/// Reading is tolerant: `isDisposed` and `response` may be missing, the field `status` of the packet NestJS sends
/// for an unknown pattern is ignored, and a disposal may arrive as a packet of its own. `"err": null` counts as no
/// error and `"response": null` as no response; a client turns the latter into `null`. The type is `non_exhaustive`:
/// use the constructors.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResponsePacket {
    /// The id of the request this answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// The value the handler returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Value>,
    /// The error, which ends the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<Value>,
    /// Tells that no more responses follow.
    #[serde(default, rename = "isDisposed", skip_serializing_if = "is_false")]
    pub is_disposed: bool,
}

/// Tells whether a flag is `false`, so that serde can leave it out.
fn is_false(flag: &bool) -> bool {
    !*flag
}

impl ResponsePacket {
    /// Creates the final response of a request, as pravel writes it: `id`, `response` and `isDisposed`.
    pub fn success(id: Option<Value>, response: Value) -> Self {
        Self {
            id,
            response: Some(response),
            err: None,
            is_disposed: true,
        }
    }

    /// Creates the final error of a request, as pravel writes it: `id`, `err` and `isDisposed`.
    pub fn failure(id: Option<Value>, err: Value) -> Self {
        Self {
            id,
            response: None,
            err: Some(err),
            is_disposed: true,
        }
    }

    /// Reads a packet from the text of a frame. Fails when the text is not a JSON object.
    pub fn from_text(text: &str) -> Result<Self, PacketError> {
        from_object_text(text)
    }

    /// Writes the packet as JSON text. Fails only when a value cannot be serialized.
    pub fn to_text(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Tells what the packet means to the caller that waits for it (rule CL3): `err` other than `null` is
    /// `ClientError::Remote`, otherwise the value of `response`, or `null` without one. A text error stays a message
    /// and anything else is kept as it is.
    pub fn into_result(self) -> Result<Value, ClientError> {
        match self.err {
            Some(error) if !error.is_null() => Err(ClientError::Remote(match error {
                Value::String(message) => RpcException::new(ExceptionBody::Message(message)),
                other => RpcException::new(ExceptionBody::Json(other)),
            })),
            _ => Ok(self.response.unwrap_or(Value::Null)),
        }
    }
}

/// Tells whether `id` is a number or a text of at most 256 characters (rule WF4).
pub(crate) fn is_valid_id(id: &Value) -> bool {
    match id {
        Value::Number(_) => true,
        Value::String(text) => {
            text.chars().take(MAX_ID_CHARS.saturating_add(1)).count() <= MAX_ID_CHARS
        }
        _ => false,
    }
}

/// Parses `text` as JSON, requires an object (a struct could otherwise be read from an array) and converts it.
fn from_object_text<T: DeserializeOwned>(text: &str) -> Result<T, PacketError> {
    let value: Value = serde_json::from_str(text).map_err(PacketError::Json)?;
    if !value.is_object() {
        return Err(PacketError::NotAnObject);
    }
    serde_json::from_value(value).map_err(PacketError::Json)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// WF3-a: the error packet NestJS sends for an unknown pattern has `status` and no `isDisposed`.
    #[test]
    fn wf3_a_status_error_without_disposal() {
        let packet = ResponsePacket::from_text(
            r#"{"id":"x1","status":"error","err":"There is no matching message handler defined in the remote service."}"#,
        )
        .unwrap();
        assert_eq!(packet.id, Some(json!("x1")));
        assert!(packet.err.is_some() && packet.response.is_none() && !packet.is_disposed);
    }

    /// WF3-a: responses, a disposal packet of its own, `isDisposed` only, and `err: null` with a response.
    #[test]
    fn wf3_a_response_shapes() {
        let value =
            ResponsePacket::from_text(r#"{"response":3,"isDisposed":true,"id":"x1"}"#).unwrap();
        assert_eq!((value.response, value.is_disposed), (Some(json!(3)), true));
        let partial = ResponsePacket::from_text(r#"{"response":1,"id":"x1"}"#).unwrap();
        assert_eq!(
            (partial.response, partial.is_disposed),
            (Some(json!(1)), false)
        );
        let disposal = ResponsePacket::from_text(r#"{"isDisposed":true,"id":"x1"}"#).unwrap();
        assert!(disposal.response.is_none() && disposal.err.is_none() && disposal.is_disposed);
        let null_error =
            ResponsePacket::from_text(r#"{"id":"x1","err":null,"response":1}"#).unwrap();
        assert_eq!(
            (null_error.err, null_error.response),
            (None, Some(json!(1)))
        );
        let error = ResponsePacket::from_text(
            r#"{"err":{"status":"error","message":"bad"},"isDisposed":true,"id":"x1"}"#,
        )
        .unwrap();
        assert_eq!(
            error.err,
            Some(json!({"status": "error", "message": "bad"}))
        );
    }

    /// CL3: what a response means to its caller: an error ends in `Remote`, otherwise the response or `null`.
    #[test]
    fn cl3_a_response_becomes_a_result() {
        let result = |text: &str| ResponsePacket::from_text(text).unwrap().into_result();
        assert_eq!(result(r#"{"id":"1","response":"x"}"#).unwrap(), json!("x"));
        assert_eq!(
            result(r#"{"id":"1","isDisposed":true}"#).unwrap(),
            Value::Null
        );
        assert_eq!(
            result(r#"{"id":"1","err":null,"response":1}"#).unwrap(),
            json!(1)
        );
        match result(r#"{"id":"1","err":"bad"}"#) {
            Err(ClientError::Remote(error)) => {
                assert_eq!(error.get_error(), &ExceptionBody::Message("bad".to_owned()));
            }
            other => panic!("{other:?}"),
        }
        match result(r#"{"id":"1","err":{"code":7},"response":1}"#) {
            Err(ClientError::Remote(error)) => {
                assert_eq!(error.get_error(), &ExceptionBody::Json(json!({"code": 7})));
            }
            other => panic!("{other:?}"),
        }
    }

    /// WF3-c: pravel writes only `id`, `response`, `err` and `isDisposed`.
    #[test]
    fn wf3_c_written_keys() {
        let success = ResponsePacket::success(Some(json!("a")), json!(null))
            .to_text()
            .unwrap();
        let parsed: Value = serde_json::from_str(&success).unwrap();
        assert_eq!(
            parsed,
            json!({"id": "a", "response": null, "isDisposed": true})
        );
        let failure =
            ResponsePacket::failure(Some(json!(7)), json!({"status": "error", "message": "x"}))
                .to_text()
                .unwrap();
        let parsed: Value = serde_json::from_str(&failure).unwrap();
        assert_eq!(
            parsed,
            json!({"id": 7, "err": {"status": "error", "message": "x"}, "isDisposed": true})
        );
    }

    /// WF3: requests and events, as NestJS sends them, and as pravel writes them.
    #[test]
    fn wf3_requests_and_events() {
        let event =
            RequestPacket::from_text(r#"{"pattern":"{\"a\":2,\"b\":1}","data":{"k":1}}"#).unwrap();
        assert_eq!(
            (event.kind(), event.pattern, event.data),
            (
                RequestKind::Event,
                json!("{\"a\":2,\"b\":1}"),
                json!({"k": 1})
            )
        );
        let request =
            RequestPacket::from_text(r#"{"data":[1,2],"id":"1","pattern":"sum","extra":true}"#)
                .unwrap();
        assert_eq!(request.kind(), RequestKind::Request);
        let written = RequestPacket::request(json!({"cmd": "sum"}), json!([1]), json!("1"))
            .to_text()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&written).unwrap(),
            json!({"pattern": {"cmd": "sum"}, "data": [1], "id": "1"})
        );
        let written = RequestPacket::event(json!("e"), json!(null))
            .to_text()
            .unwrap();
        assert!(!written.contains("\"id\""));
        let bare = RequestPacket::from_text("{}").unwrap();
        assert_eq!(bare.kind(), RequestKind::Event);
        assert_eq!((bare.pattern, bare.data), (Value::Null, Value::Null));
    }

    /// WF4-a and WF4-b: valid and invalid ids; `null` counts as absent.
    #[test]
    fn wf4_ids() {
        let kind = |id: &str| {
            RequestPacket::from_text(&format!(r#"{{"pattern":"p","id":{id}}}"#))
                .unwrap()
                .kind()
        };
        assert_eq!(kind("7"), RequestKind::Request);
        assert_eq!(kind("\"x\""), RequestKind::Request);
        assert_eq!(
            kind(&format!("\"{}\"", "a".repeat(256))),
            RequestKind::Request
        );
        assert_eq!(
            kind(&format!("\"{}\"", "😀".repeat(256))),
            RequestKind::Request
        );
        assert_eq!(kind("null"), RequestKind::Event);
        assert_eq!(kind("{}"), RequestKind::InvalidId);
        assert_eq!(kind("true"), RequestKind::InvalidId);
        assert_eq!(kind("[1]"), RequestKind::InvalidId);
        assert_eq!(
            kind(&format!("\"{}\"", "a".repeat(257))),
            RequestKind::InvalidId
        );
    }

    /// TS1: text that is not a JSON object is an error value, for both packet types.
    #[test]
    fn ts1_not_an_object() {
        for text in [
            "", "5", "[]", "[1,2,3]", "\"x\"", "null", "{", "{} x", "{\"a\":}",
        ] {
            assert!(RequestPacket::from_text(text).is_err(), "{text:?}");
            assert!(ResponsePacket::from_text(text).is_err(), "{text:?}");
        }
        assert!(matches!(
            RequestPacket::from_text("[]"),
            Err(PacketError::NotAnObject)
        ));
        assert!(matches!(
            RequestPacket::from_text("{"),
            Err(PacketError::Json(_))
        ));
        let deep = format!("{{\"data\":{}{}}}", "[".repeat(200), "]".repeat(200));
        assert!(RequestPacket::from_text(&deep).is_err());
        assert!(!PacketError::NotAnObject.to_string().is_empty());
    }
}

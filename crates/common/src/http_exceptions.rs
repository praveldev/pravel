//! `HttpException` and its built-in subclasses.

use std::{error::Error, fmt, ops::Deref};

use http::StatusCode;
use serde_json::{Value, json};

/// Response carried by an [`HttpException`].
#[derive(Debug, Clone, PartialEq)]
pub enum ExceptionBody {
    /// A message; the default filter wraps it as `{"statusCode", "message"}`.
    Message(String),
    /// A complete JSON body, sent unchanged.
    Json(Value),
}

impl From<&str> for ExceptionBody {
    /// Creates a message.
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}

impl From<String> for ExceptionBody {
    /// Creates a message.
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<Value> for ExceptionBody {
    /// Creates a complete JSON body.
    fn from(body: Value) -> Self {
        Self::Json(body)
    }
}

/// Error with an HTTP status and a response body (`HttpException`).
#[derive(Debug)]
pub struct HttpException {
    response: ExceptionBody,
    status: StatusCode,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl HttpException {
    /// Creates an exception with a message or a complete JSON body.
    pub fn new(response: impl Into<ExceptionBody>, status: StatusCode) -> Self {
        Self {
            response: response.into(),
            status,
            cause: None,
        }
    }

    /// Attaches the original error (`options.cause`). It is available through `source()` and never sent to the client.
    pub fn with_cause<E: Error + Send + Sync + 'static>(self, cause: E) -> Self {
        Self {
            cause: Some(Box::new(cause)),
            ..self
        }
    }

    /// Returns the HTTP status (`getStatus`).
    pub fn get_status(&self) -> StatusCode {
        self.status
    }

    /// Returns the message or JSON body as given (`getResponse`).
    pub fn get_response(&self) -> &ExceptionBody {
        &self.response
    }
}

impl fmt::Display for HttpException {
    /// Writes the message, the `message` field of the JSON body, or the status.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match &self.response {
            ExceptionBody::Message(message) => Some(message.as_str()),
            ExceptionBody::Json(body) => body.get("message").and_then(Value::as_str),
        };
        match message {
            Some(message) => f.write_str(message),
            None => write!(f, "HTTP exception {}", self.status),
        }
    }
}

impl Error for HttpException {
    /// Returns the cause.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

/// Builds the body of a built-in subclass (`HttpException.createBody`).
/// Without a message, the description takes its place.
fn create_body(message: &str, description: &str, status: StatusCode) -> Value {
    if message.is_empty() {
        json!({ "message": description, "statusCode": status.as_u16() })
    } else {
        json!({ "message": message, "error": description, "statusCode": status.as_u16() })
    }
}

/// Defines the subclasses. Each is a newtype whose `source()` is the inner `HttpException`,
/// which is what makes filters on `HttpException` catch it.
macro_rules! http_exceptions {
    ($($name:ident, $status:ident, $code:literal, $description:literal;)*) => {
        $(
            #[doc = concat!("HTTP ", $code, " ", $description, " (`", stringify!($name), "`).")]
            #[derive(Debug)]
            pub struct $name(HttpException);

            impl $name {
                /// Creates the exception with a message and the default description.
                pub fn new(message: impl Into<String>) -> Self {
                    Self::with_description(message, $description)
                }

                /// Creates the exception with a message and a custom `error` description.
                pub fn with_description(
                    message: impl Into<String>,
                    description: impl Into<String>,
                ) -> Self {
                    let status = StatusCode::$status;
                    Self::from_body(create_body(&message.into(), &description.into(), status))
                }

                /// Creates the exception with a complete JSON body.
                pub fn from_body(body: Value) -> Self {
                    Self(HttpException::new(body, StatusCode::$status))
                }

                /// Attaches the original error (`options.cause`). It is never sent to the client.
                pub fn with_cause<E: Error + Send + Sync + 'static>(self, cause: E) -> Self {
                    Self(self.0.with_cause(cause))
                }
            }

            impl Default for $name {
                /// Creates the exception without a message, like the constructor without arguments in NestJS.
                fn default() -> Self {
                    Self::new("")
                }
            }

            impl Deref for $name {
                type Target = HttpException;

                /// Returns the inner exception, as the subclass inherits its members in NestJS.
                fn deref(&self) -> &HttpException {
                    &self.0
                }
            }

            impl fmt::Display for $name {
                /// Writes the message.
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    self.0.fmt(f)
                }
            }

            impl Error for $name {
                /// Returns the inner `HttpException`, the "parent class".
                fn source(&self) -> Option<&(dyn Error + 'static)> {
                    Some(&self.0)
                }
            }
        )*

        /// Default instance of every subclass with its expected status and description.
        #[cfg(test)]
        fn all_defaults() -> Vec<(crate::Exception, u16, &'static str)> {
            vec![$(($name::default().into(), $code, $description)),*]
        }
    };
}

http_exceptions! {
    BadRequestException, BAD_REQUEST, 400, "Bad Request";
    UnauthorizedException, UNAUTHORIZED, 401, "Unauthorized";
    ForbiddenException, FORBIDDEN, 403, "Forbidden";
    NotFoundException, NOT_FOUND, 404, "Not Found";
    MethodNotAllowedException, METHOD_NOT_ALLOWED, 405, "Method Not Allowed";
    NotAcceptableException, NOT_ACCEPTABLE, 406, "Not Acceptable";
    RequestTimeoutException, REQUEST_TIMEOUT, 408, "Request Timeout";
    ConflictException, CONFLICT, 409, "Conflict";
    GoneException, GONE, 410, "Gone";
    PreconditionFailedException, PRECONDITION_FAILED, 412, "Precondition Failed";
    PayloadTooLargeException, PAYLOAD_TOO_LARGE, 413, "Payload Too Large";
    UnsupportedMediaTypeException, UNSUPPORTED_MEDIA_TYPE, 415, "Unsupported Media Type";
    ImATeapotException, IM_A_TEAPOT, 418, "I'm a teapot";
    MisdirectedException, MISDIRECTED_REQUEST, 421, "Misdirected";
    UnprocessableEntityException, UNPROCESSABLE_ENTITY, 422, "Unprocessable Entity";
    InternalServerErrorException, INTERNAL_SERVER_ERROR, 500, "Internal Server Error";
    NotImplementedException, NOT_IMPLEMENTED, 501, "Not Implemented";
    BadGatewayException, BAD_GATEWAY, 502, "Bad Gateway";
    ServiceUnavailableException, SERVICE_UNAVAILABLE, 503, "Service Unavailable";
    GatewayTimeoutException, GATEWAY_TIMEOUT, 504, "Gateway Timeout";
    HttpVersionNotSupportedException, HTTP_VERSION_NOT_SUPPORTED, 505, "HTTP Version Not Supported";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every subclass has the documented status and the short default body.
    #[test]
    fn defaults_match_the_table() {
        let all = all_defaults();
        assert_eq!(all.len(), 21);
        for (exception, code, description) in all {
            let http = exception.as_http().unwrap();
            assert_eq!(http.get_status().as_u16(), code);
            let expected = json!({ "message": description, "statusCode": code });
            assert_eq!(http.get_response(), &ExceptionBody::Json(expected));
        }
    }

    /// A message adds the `error` description, which can be replaced.
    #[test]
    fn message_and_description() {
        let body = |exception: NotFoundException| exception.0.response;
        assert_eq!(
            body(NotFoundException::new("x")),
            json!({ "message": "x", "error": "Not Found", "statusCode": 404 }).into()
        );
        assert_eq!(
            body(NotFoundException::with_description("x", "No cat")),
            json!({ "message": "x", "error": "No cat", "statusCode": 404 }).into()
        );
        assert_eq!(NotFoundException::new("x").to_string(), "x");
    }

    /// Subclasses have the members of `HttpException`, also after attaching a cause.
    #[test]
    fn inherited_members() {
        let exception = NotFoundException::new("x").with_cause(std::io::Error::other("cause"));
        assert_eq!(exception.get_status(), StatusCode::NOT_FOUND);
        assert!(matches!(exception.get_response(), ExceptionBody::Json(_)));
    }
}

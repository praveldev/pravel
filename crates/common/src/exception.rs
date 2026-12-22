//! The type every pipeline error travels as, and the default response for it.

use std::{error::Error, fmt};

use http::StatusCode;
use serde_json::json;

use crate::{ExceptionBody, HttpException, Reply};

/// Text of an [`RpcException`] that has neither a message nor a `message` field.
const DEFAULT_RPC_MESSAGE: &str = "Rpc Exception";

/// How many `source()` steps separate an error from the `HttpException` it extends, at most.
/// Two steps cover a user type extending a built-in subclass.
const MAX_EXTENDS_STEPS: usize = 2;

/// Any error travelling through the pipeline, the value thrown in NestJS.
///
/// `?` converts every [`std::error::Error`] into it. It deliberately does not implement
/// `std::error::Error` itself, because that would conflict with this conversion.
///
/// # Extending an HTTP exception
///
/// Rust has no inheritance, so `source()` stands in for `extends`. When an [`HttpException`] is found at
/// the error itself or within two `source()` steps, the exception counts as every type on the way to
/// that `HttpException`. A user type therefore extends `NotFoundException` by returning it from
/// `source()`, and is caught by filters for the user type, `NotFoundException` and `HttpException`.
///
/// The rule also applies to an error that wraps an `HttpException` obtained elsewhere, for example from a
/// client library: it is answered with that status. Do not return it from `source()` if that is not wanted.
/// A cause attached with `with_cause` never matches.
pub struct Exception(Box<dyn Error + Send + Sync + 'static>);

impl<E: Error + Send + Sync + 'static> From<E> for Exception {
    /// Boxes the error.
    fn from(error: E) -> Self {
        Self(Box::new(error))
    }
}

/// What a background function reports when it ends: nothing, or a `Result` whose error is an [`Exception`]. A job
/// or a listener may return either, so `bind` of the crates that find them takes any future with this output.
pub trait Outcome {
    /// Turns the outcome into a result.
    fn into_outcome(self) -> Result<(), Exception>;
}

impl Outcome for () {
    /// Always succeeds.
    fn into_outcome(self) -> Result<(), Exception> {
        Ok(())
    }
}

impl<T, E: Into<Exception>> Outcome for Result<T, E> {
    /// Drops the value and converts the error.
    fn into_outcome(self) -> Result<(), Exception> {
        self.map(drop).map_err(Into::into)
    }
}

impl Exception {
    /// Returns the underlying error.
    pub fn as_error(&self) -> &(dyn Error + Send + Sync + 'static) {
        &*self.0
    }

    /// Finds this exception as `T`, like `instanceof` in NestJS, following the rule described on the type.
    /// Returns `None` when it is not a `T`.
    pub fn downcast_ref<T: Error + 'static>(&self) -> Option<&T> {
        let steps = self.http_step().map_or(0, |(step, _)| step);
        self.chain()
            .take(steps + 1)
            .find_map(|error| error.downcast_ref())
    }

    /// Returns the HTTP part, or `None` for an error that is not an `HttpException`.
    pub fn as_http(&self) -> Option<&HttpException> {
        self.http_step().map(|(_, http)| http)
    }

    /// Finds the `HttpException` this error extends, with its distance in `source()` steps.
    fn http_step(&self) -> Option<(usize, &HttpException)> {
        self.chain()
            .take(MAX_EXTENDS_STEPS + 1)
            .enumerate()
            .find_map(|(step, error)| Some((step, error.downcast_ref()?)))
    }

    /// Iterates over the error and its sources, outermost first.
    fn chain(&self) -> impl Iterator<Item = &(dyn Error + 'static)> {
        let outermost: &(dyn Error + 'static) = &*self.0;
        std::iter::successors(Some(outermost), |&error| error.source())
    }
}

impl fmt::Debug for Exception {
    /// Formats the underlying error.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for Exception {
    /// Formats the underlying error.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Types an exception filter can name in `@Catch()`: every error type, and [`Exception`] for all of them.
pub trait Catch: 'static {
    /// Views the exception as `Self`, or returns `None` when it has another type.
    fn select(exception: &Exception) -> Option<&Self>;
}

impl<E: Error + Send + Sync + 'static> Catch for E {
    /// Follows [`Exception::downcast_ref`].
    fn select(exception: &Exception) -> Option<&Self> {
        exception.downcast_ref()
    }
}

impl Catch for Exception {
    /// Matches every exception.
    fn select(exception: &Exception) -> Option<&Self> {
        Some(exception)
    }
}

/// Error of a message handler whose content is sent to the caller (`RpcException`).
///
/// Every other exception reaches the caller as "Internal server error" only. It is matched by its own type
/// only: a filter for `HttpException` does not catch it.
#[derive(Debug, Clone)]
pub struct RpcException {
    error: ExceptionBody,
}

impl RpcException {
    /// Creates an exception from a message or a JSON value.
    pub fn new(error: impl Into<ExceptionBody>) -> Self {
        Self {
            error: error.into(),
        }
    }

    /// Returns the message or JSON value as given (`getError`).
    pub fn get_error(&self) -> &ExceptionBody {
        &self.error
    }
}

impl fmt::Display for RpcException {
    /// Writes the message, the string field `message` of a JSON object, or "Rpc Exception".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match &self.error {
            ExceptionBody::Message(message) => Some(message.as_str()),
            ExceptionBody::Json(body) => body.get("message").and_then(serde_json::Value::as_str),
        };
        f.write_str(message.unwrap_or(DEFAULT_RPC_MESSAGE))
    }
}

impl Error for RpcException {}

/// Builds the framework's default HTTP response for an exception (`BaseExceptionFilter`). Logs non-HTTP errors.
pub fn default_exception_reply(exception: &Exception) -> Reply {
    let Some(http) = exception.as_http() else {
        tracing::error!(error = ?exception, "unhandled exception: {exception}");
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        return message_reply(status, "Internal server error");
    };
    match http.get_response() {
        ExceptionBody::Json(body) => Reply::data(body.clone()).with_status(http.get_status()),
        ExceptionBody::Message(message) => message_reply(http.get_status(), message),
    }
}

/// Builds the `{"statusCode", "message"}` reply.
fn message_reply(status: StatusCode, message: &str) -> Reply {
    Reply::data(json!({ "statusCode": status.as_u16(), "message": message })).with_status(status)
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::{ConflictException, NotFoundException};

    /// Error whose `source()` is configurable.
    #[derive(Debug)]
    struct Wrapper<E>(E);

    impl<E: fmt::Debug> fmt::Display for Wrapper<E> {
        /// Writes a fixed text.
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("wrapper")
        }
    }

    impl<E: Error + 'static> Error for Wrapper<E> {
        /// Returns the wrapped error.
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    /// DM-R4: `()`, a `Result` of any value and a `Result` of an error or of an `Exception` are outcomes.
    #[test]
    fn outcome_of_unit_and_results() {
        assert!(().into_outcome().is_ok());
        assert!(Ok::<u8, io::Error>(1).into_outcome().is_ok());
        let failed = Err::<(), _>(io::Error::other("disk")).into_outcome();
        assert_eq!(
            failed.err().map(|error| error.to_string()).as_deref(),
            Some("disk")
        );
        let again = Err::<(), _>(Exception::from(NotFoundException::new("x"))).into_outcome();
        assert!(again.err().is_some_and(|error| error.as_http().is_some()));
    }

    /// A built-in subclass is itself and an `HttpException`, and nothing else.
    #[test]
    fn built_in_subclass() {
        let exception = Exception::from(NotFoundException::new("x"));
        assert!(exception.downcast_ref::<NotFoundException>().is_some());
        assert!(exception.downcast_ref::<HttpException>().is_some());
        assert!(exception.downcast_ref::<ConflictException>().is_none());
        assert!(Exception::select(&exception).is_some());
    }

    /// A user type extends the whole chain down to `HttpException`.
    #[test]
    fn user_type_extends_built_in() {
        let exception = Exception::from(Wrapper(NotFoundException::new("x")));
        assert!(
            exception
                .downcast_ref::<Wrapper<NotFoundException>>()
                .is_some()
        );
        assert!(exception.downcast_ref::<NotFoundException>().is_some());
        assert_eq!(exception.as_http().unwrap().get_status(), 404);
    }

    /// Causes below the `HttpException` never match.
    #[test]
    fn cause_does_not_match() {
        let cause = io::Error::other("secret");
        let exception = Exception::from(NotFoundException::new("x").with_cause(cause));
        assert!(exception.downcast_ref::<io::Error>().is_none());
        let http = exception.as_http().unwrap();
        assert_eq!(http.source().unwrap().to_string(), "secret");
    }

    /// Without an `HttpException` in reach, only the outermost type matches.
    #[test]
    fn plain_errors_match_the_outermost_type_only() {
        let exception = Exception::from(Wrapper(io::Error::other("x")));
        assert!(exception.downcast_ref::<Wrapper<io::Error>>().is_some());
        assert!(exception.downcast_ref::<io::Error>().is_none());

        let too_deep = Exception::from(Wrapper(Wrapper(NotFoundException::new("x"))));
        assert!(too_deep.as_http().is_none());
        assert!(too_deep.downcast_ref::<NotFoundException>().is_none());
    }

    /// The text of an `RpcException` comes from its message, its `message` field or a default.
    #[test]
    fn rpc_exception_text() {
        assert_eq!(RpcException::new("boom").to_string(), "boom");
        assert_eq!(
            RpcException::new(json!({ "message": "m" })).to_string(),
            "m"
        );
        assert_eq!(
            RpcException::new(json!({ "code": 1 })).to_string(),
            DEFAULT_RPC_MESSAGE
        );
        assert_eq!(
            RpcException::new(json!({ "message": 1 })).to_string(),
            DEFAULT_RPC_MESSAGE
        );
        assert_eq!(RpcException::new(json!(5)).to_string(), DEFAULT_RPC_MESSAGE);
        let exception = RpcException::new(json!([1]));
        assert_eq!(exception.get_error(), &ExceptionBody::Json(json!([1])));
    }

    /// An `RpcException` is matched by its own type only (rule RX5), and is not an HTTP exception.
    #[test]
    fn rpc_exception_is_matched_by_its_own_type() {
        let exception = Exception::from(RpcException::new("x"));
        assert!(exception.downcast_ref::<RpcException>().is_some());
        assert!(exception.downcast_ref::<HttpException>().is_none());
        assert!(exception.downcast_ref::<NotFoundException>().is_none());
        assert!(exception.as_http().is_none());
        let http = Exception::from(NotFoundException::new("x"));
        assert!(http.downcast_ref::<RpcException>().is_none());
    }

    /// Non-HTTP errors become an opaque 500; plain messages get the short body.
    #[test]
    fn default_replies() {
        let reply = default_exception_reply(&io::Error::other("secret").into());
        assert_eq!(reply.status(), Some(StatusCode::INTERNAL_SERVER_ERROR));
        assert_eq!(
            reply.into_value().unwrap(),
            json!({ "statusCode": 500, "message": "Internal server error" })
        );
        let teapot = HttpException::new("m", StatusCode::IM_A_TEAPOT);
        assert_eq!(
            default_exception_reply(&teapot.into())
                .into_value()
                .unwrap(),
            json!({ "statusCode": 418, "message": "m" })
        );
    }
}

//! Turns an error that the service sent into an HTTP answer.

use pravel::prelude::*;
use serde_json::json;

/// Answers 400 with the content of an `RpcException` that the service sent.
///
/// It catches only `ClientError::Remote`. The other errors, such as a service that cannot be reached, are not the
/// fault of the caller: they reach the default answer, 500 "Internal server error".
#[injectable]
impl ExceptionFilter for ClientErrorFilter {
    /// `@Catch(ClientError)`
    type Exception = ClientError;

    /// Accepts only the errors that the service itself sent.
    fn matches(exception: &Exception) -> bool {
        matches!(
            exception.downcast_ref::<ClientError>(),
            Some(ClientError::Remote(_))
        )
    }

    /// Builds the answer: status 400, the message of the service, and what it sent as `error`.
    async fn catch(exception: &ClientError, _host: &ArgumentsHost) -> Result<Reply> {
        let ClientError::Remote(remote) = exception else {
            return Err(InternalServerErrorException::new("Internal server error").into());
        };
        let error = match remote.get_error() {
            ExceptionBody::Json(value) => value.clone(),
            ExceptionBody::Message(message) => json!(message),
        };
        let body = json!({ "statusCode": 400, "message": remote.to_string(), "error": error });
        Ok(Reply::data(body).with_status(StatusCode::BAD_REQUEST))
    }
}

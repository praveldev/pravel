//! Exception filter for database errors.

use pravel::prelude::*;
use serde_json::json;

use crate::database::DbError;

/// Maps database errors to HTTP replies.
pub struct DbErrorFilter;

impl ExceptionFilter for DbErrorFilter {
    type Exception = DbError;

    /// Answers 409 for conflicts and 503 for everything else, without exposing details.
    async fn catch(&self, exception: &DbError, _host: &ArgumentsHost) -> Result<Reply> {
        let (status, message) = match exception {
            DbError::Conflict => (StatusCode::CONFLICT, "Already exists"),
            DbError::NotConnected => (StatusCode::SERVICE_UNAVAILABLE, "Database unavailable"),
        };
        let body = json!({ "statusCode": status.as_u16(), "message": message });
        Ok(Reply::data(body).with_status(status))
    }
}

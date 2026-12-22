//! Exception filter for database errors.

use pravel::prelude::*;
use serde_json::json;
use sqlx::Error;

/// Answers errors of the database. The answer never contains text from the database.
#[injectable]
impl ExceptionFilter for DbErrorFilter {
    /// `@Catch(QueryFailedError)`
    type Exception = Error;

    /// Answers 409 for a value that must be unique, 503 when the database is away, and 500 for anything else.
    async fn catch(exception: &Error, _host: &ArgumentsHost) -> Result<Reply> {
        let (status, message) = match exception {
            Error::Database(error) if error.is_unique_violation() => {
                (StatusCode::CONFLICT, "Already exists")
            }
            error if is_away(error) => {
                tracing::warn!(%error, "database unavailable");
                (StatusCode::SERVICE_UNAVAILABLE, "Database unavailable")
            }
            error => {
                tracing::error!(%error, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
            }
        };
        let body = json!({ "statusCode": status.as_u16(), "message": message });
        Ok(Reply::data(body).with_status(status))
    }
}

/// Reports whether the database cannot be reached. PostgreSQL uses the codes `57P..` while it stops or starts.
fn is_away(error: &Error) -> bool {
    match error {
        Error::PoolTimedOut | Error::PoolClosed | Error::Io(_) => true,
        Error::Database(error) => error.code().is_some_and(|code| code.starts_with("57P")),
        _ => false,
    }
}

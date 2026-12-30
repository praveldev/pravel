//! Without `#[pravel::main]` or `pravel::run`, no application is created.
//!
//! The mark of the start holds for the whole process, so nothing in this binary may call `run`; `start_by_run.rs` is
//! the other half. A build with `pravel-testing`, such as `cargo test --workspace`, has no check: run
//! `cargo test -p pravel` for it.

#![deny(warnings)]

use pravel::{AppError, prelude::*};

/// A module that must never be created.
struct Untouched;

impl Module for Untouched {
    type Imports = ();

    /// Fails the test: the refusal comes before any module.
    async fn create((): ()) -> Result<Self> {
        Err(InternalServerErrorException::new("a module was created").into())
    }
}

/// The text of the refusal.
const TEXT: &str = "the application was not started by `#[pravel::main]`. Put `#[pravel::main]` on `async fn main()` \
                    in place of `#[tokio::main]`, or call `pravel::run`. In a test, add `pravel-testing` to the \
                    dev-dependencies";

/// Returns the text of the refusal, or what came instead.
fn outcome<T>(result: std::result::Result<T, AppError>) -> String {
    match result {
        Err(error @ AppError::NotStartedByMain) => error.to_string(),
        Err(error) => format!("another error: {error}"),
        Ok(_) => "an application was created".to_owned(),
    }
}

/// Every way of creating an application is refused on a runtime that pravel did not start.
#[tokio::test]
async fn a_runtime_of_tokio_creates_no_application() {
    if !pravel::__private::START_IS_CHECKED {
        return;
    }
    assert_eq!(outcome(Factory::create::<Untouched>().await), TEXT);
    assert_eq!(
        outcome(Factory::create_application_context::<Untouched>().await),
        TEXT
    );
    #[cfg(feature = "microservices")]
    {
        let server = TcpServer::new("127.0.0.1", 0);
        assert_eq!(
            outcome(Factory::create_microservice::<Untouched>(server).await),
            TEXT
        );
    }
}

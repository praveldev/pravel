//! `pravel::run` starts a program that may create applications. `start_refused.rs` is the other half.

#![deny(warnings)]

use pravel::{AppError, prelude::*};

/// A module with nothing in it.
struct Empty;

impl Module for Empty {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }
}

/// Every way of creating an application works inside `run`, and on tasks of its runtime.
#[test]
fn run_allows_an_application() {
    let created: std::result::Result<(), AppError> = pravel::run(async {
        Factory::create::<Empty>().await?;
        Factory::create_application_context::<Empty>().await?;
        #[cfg(feature = "microservices")]
        Factory::create_microservice::<Empty>(TcpServer::new("127.0.0.1", 0)).await?;
        Ok(())
    });
    assert!(created.is_ok(), "{created:?}");
}

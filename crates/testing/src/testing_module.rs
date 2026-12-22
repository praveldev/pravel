//! The created modules of a test.

use std::{fmt, sync::Arc};

use pravel_core::{App, AppError, ApplicationContext, Module, overrides::Compiled};
use pravel_platform_axum::AxumAdapter;

/// The created modules of a test (`TestingModule`). No lifecycle hook has run yet.
///
/// An application that a constructor starts inside `compile` also sees the overrides. A fake that two modules share
/// gets its hooks once for each module.
pub struct TestingModule<M> {
    compiled: Compiled<M>,
}

impl<M> fmt::Debug for TestingModule<M> {
    /// Writes the name of the type only; the modules need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestingModule").finish_non_exhaustive()
    }
}

impl<M: Module> TestingModule<M> {
    /// Wraps the modules that `compile` created.
    pub(crate) fn new(compiled: Compiled<M>) -> Self {
        Self { compiled }
    }

    /// Returns a provider or controller of any module, exported or not (`get`). Call it before the module becomes an
    /// application. Fails when there is none, or when two modules have different instances.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, AppError> {
        self.compiled.get::<T>()
    }

    /// Turns the module into an HTTP application on Axum (`createNestApplication`). Configure it as `main` does,
    /// then call `init`.
    pub fn create_application(self) -> App<M, AxumAdapter> {
        self.compiled.into_app(AxumAdapter::new())
    }

    /// Turns the module into an application without HTTP and runs the init hooks (`init` of a `TestingModule`).
    /// Fails when a hook fails, after running the shutdown hooks.
    pub async fn create_application_context(self) -> Result<ApplicationContext<M>, AppError> {
        self.compiled.into_context().await
    }
}

#[cfg(feature = "microservices")]
mod microservices {
    //! The parts of a testing module that need `pravel-microservices`.

    use pravel_core::NoHttp;
    use pravel_microservices::{Microservice, Transport};

    use super::{AppError, Module, TestingModule};
    use crate::in_memory::{InMemoryServer, TestMicroservice, start};

    impl<M: Module> TestingModule<M> {
        /// Turns the module into a microservice on a transport of your choice (`createNestMicroservice`).
        pub fn create_microservice(self, transport: impl Transport) -> Microservice<M> {
            Microservice::from_app(self.compiled.into_app(NoHttp), transport)
        }

        /// Starts the module as a microservice in this process, without a port. Returns when it accepts messages.
        /// Fails when `init` fails.
        pub async fn start_microservice(self) -> Result<TestMicroservice, AppError> {
            self.start_microservice_with(|_| {}).await
        }

        /// Like `start_microservice`, after `configure` has added global components, as `main` would.
        pub async fn start_microservice_with(
            self,
            configure: impl FnOnce(&mut Microservice<M>),
        ) -> Result<TestMicroservice, AppError> {
            let (server, slot) = InMemoryServer::new();
            let mut service = self.create_microservice(server);
            configure(&mut service);
            start(service, slot).await
        }
    }
}

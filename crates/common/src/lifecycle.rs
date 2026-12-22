//! Lifecycle hook traits, named as in NestJS.

use std::future::Future;

use crate::Result;

/// Hook run while the application initializes (`OnModuleInit`).
pub trait OnModuleInit: Send + Sync + 'static {
    /// Runs once the module's dependencies are initialized. An error aborts initialization.
    fn on_module_init(&self) -> impl Future<Output = Result<()>> + Send;
}

/// Hook run once every module is initialized (`OnApplicationBootstrap`).
pub trait OnApplicationBootstrap: Send + Sync + 'static {
    /// Runs after every module is initialized, before connections are accepted. An error aborts initialization.
    fn on_application_bootstrap(&self) -> impl Future<Output = Result<()>> + Send;
}

/// First shutdown hook (`OnModuleDestroy`).
pub trait OnModuleDestroy: Send + Sync + 'static {
    /// Runs first during shutdown, while requests may still be served. Errors are logged; shutdown continues.
    fn on_module_destroy(&self) -> impl Future<Output = Result<()>> + Send;
}

/// Second shutdown hook (`BeforeApplicationShutdown`).
pub trait BeforeApplicationShutdown: Send + Sync + 'static {
    /// Runs before the server stops accepting connections. Errors are logged; shutdown continues.
    fn before_application_shutdown(
        &self,
        signal: Option<ShutdownSignal>,
    ) -> impl Future<Output = Result<()>> + Send;
}

/// Last shutdown hook (`OnApplicationShutdown`).
pub trait OnApplicationShutdown: Send + Sync + 'static {
    /// Runs after connections are drained. Release resources used by requests here. Errors are logged.
    fn on_application_shutdown(
        &self,
        signal: Option<ShutdownSignal>,
    ) -> impl Future<Output = Result<()>> + Send;
}

/// Operating system signal that started the shutdown (`ShutdownSignal`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownSignal {
    /// Interrupt, usually Ctrl+C.
    Sigint,
    /// Termination request, usually from a process manager.
    Sigterm,
}

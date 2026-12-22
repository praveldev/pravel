//! Testing module, overrides and in-process requests for pravel.
//!
//! This crate corresponds to `@nestjs/testing` and `supertest`. Put it in `[dev-dependencies]`: it turns on the
//! feature `__testing` of `pravel-core`, which lets a test replace providers and enhancers while its modules are
//! created. Nothing is replaced in an application that does not depend on this crate.
//!
//! ```
//! # use pravel_common::Result;
//! # use pravel_core::Module;
//! # use pravel_testing::Test;
//! # struct AppModule;
//! # impl Module for AppModule {
//! #     type Imports = ();
//! #     async fn create((): ()) -> Result<Self> { Ok(Self) }
//! # }
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), pravel_core::AppError> {
//! let module = Test::create_testing_module::<AppModule>().compile().await?;
//! let mut app = module.create_application();
//! app.init().await?;
//! # Ok(()) }
//! ```

mod builder;
#[cfg(doctest)]
mod compile_errors;
#[cfg(feature = "microservices")]
mod in_memory;
mod request;
mod testing_module;

pub use builder::{
    OverrideFilter, OverrideGuard, OverrideInterceptor, OverridePipe, OverrideProvider, Test,
    TestingModuleBuilder,
};
#[cfg(feature = "microservices")]
pub use in_memory::TestMicroservice;
pub use request::{TestAgent, TestRequest, TestResponse, request};
pub use testing_module::TestingModule;

#[cfg(test)]
mod tests;

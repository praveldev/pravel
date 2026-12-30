//! Creation of applications.

use pravel_common::Result;

use crate::{
    App, AppError, ApplicationContext, HttpAdapter, Module, module::ModuleLoader, module_depth,
};

/// Creates applications (`NestFactory`). The `pravel` crate adds `create`, which uses Axum.
pub struct Factory;

impl Factory {
    /// Creates every module and an HTTP application on `adapter` (`NestFactory.create`).
    /// Does not run lifecycle hooks. Fails when a module fails to build, or with `AppError::NotStartedByMain`
    /// outside [`run`](crate::run) and `#[pravel::main]`.
    pub async fn create_with_adapter<M: Module, A: HttpAdapter>(
        adapter: A,
    ) -> Result<App<M, A>, AppError> {
        // Does not compile when modules import each other in a cycle.
        let _ = const { module_depth::<M>() };
        let (root, graph) = ModuleLoader::load_root::<M>().await?;
        Ok(App::new(root, graph, adapter))
    }

    /// Creates every module without HTTP, then runs the init hooks (`NestFactory.createApplicationContext`).
    /// Fails when a module or a hook fails; after a failed hook, the shutdown hooks run before returning.
    /// Fails with `AppError::NotStartedByMain` outside [`run`](crate::run) and `#[pravel::main]`.
    pub async fn create_application_context<M: Module>() -> Result<ApplicationContext<M>, AppError>
    {
        // Does not compile when modules import each other in a cycle.
        let _ = const { module_depth::<M>() };
        let (root, graph) = ModuleLoader::load_root::<M>().await?;
        ApplicationContext::start(root, graph).await
    }
}

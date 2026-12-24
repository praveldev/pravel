//! Creation of modules and application contexts: rules M1 to M3 and scenarios F1.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/scanner.ts`, `packages/core/injector/container.ts`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use pravel::prelude::*;
use pravel_parity::*;

/// Shared service, exported by [`SharedModule`].
struct Service;

/// Module owning the service. Counts how often it is created through [`CREATED`].
struct SharedModule(Arc<Service>);

tokio::task_local! {
    /// Number of times the current test created [`SharedModule`].
    static CREATED: Arc<AtomicUsize>;
}

impl Module for SharedModule {
    type Imports = ();

    /// Counts the creation.
    async fn create((): ()) -> Result<Self> {
        CREATED.with(|created| created.fetch_add(1, Ordering::SeqCst));
        Ok(Self(Arc::new(Service)))
    }
}

impl Export<Service> for SharedModule {
    /// Hands out the shared service.
    fn export(&self) -> Arc<Service> {
        self.0.clone()
    }
}

/// One of several modules importing [`SharedModule`].
struct Importer<const NAME: char>(Arc<Service>);

impl<const NAME: char> Module for Importer<NAME> {
    type Imports = (Arc<SharedModule>,);

    /// Keeps the imported service.
    async fn create((shared,): Self::Imports) -> Result<Self> {
        Ok(Self(shared.get()))
    }
}

/// Root of the module graphs. Exports the services its imports received.
struct Root(Arc<Vec<Arc<Service>>>);

impl Module for Root {
    type Imports = (Arc<Importer<'A'>>, Arc<Importer<'B'>>, Arc<Importer<'C'>>);

    /// Collects the services of the three importers.
    async fn create((a, b, c): Self::Imports) -> Result<Self> {
        Ok(Self(Arc::new(vec![a.0.clone(), b.0.clone(), c.0.clone()])))
    }
}

impl Export<Vec<Arc<Service>>> for Root {
    /// Hands out the collected services.
    fn export(&self) -> Arc<Vec<Arc<Service>>> {
        self.0.clone()
    }
}

/// Root of a diamond: two importers of one module.
struct Diamond([Arc<Service>; 2]);

impl Module for Diamond {
    type Imports = (Arc<Importer<'A'>>, Arc<Importer<'B'>>);

    /// Collects the services of the two importers.
    async fn create((a, b): Self::Imports) -> Result<Self> {
        Ok(Self([a.0.clone(), b.0.clone()]))
    }
}

impl Export<[Arc<Service>; 2]> for Diamond {
    /// Hands out the collected services.
    fn export(&self) -> Arc<[Arc<Service>; 2]> {
        Arc::new(self.0.clone())
    }
}

/// Creates an application and returns how often [`SharedModule`] was created.
async fn create_counting<M: Module>() -> (App<M, AxumAdapter>, usize) {
    let created = Arc::new(AtomicUsize::new(0));
    let app = CREATED.scope(created.clone(), Factory::create::<M>()).await;
    (app.unwrap(), created.load(Ordering::SeqCst))
}

/// M1: in a diamond, the shared module is created once and both importers hold the same instance.
#[tokio::test]
async fn m1_a_diamond() {
    let (app, created) = create_counting::<Diamond>().await;
    let services: Arc<[Arc<Service>; 2]> = app.get();
    assert_eq!(created, 1);
    assert!(Arc::ptr_eq(&services[0], &services[1]));
}

/// M1: the same holds for three importers.
#[tokio::test]
async fn m1_b_three_importers() {
    let (app, created) = create_counting::<Root>().await;
    let services: Arc<Vec<Arc<Service>>> = app.get();
    assert_eq!(created, 1);
    assert_eq!(services.len(), 3);
    for service in services.iter() {
        assert!(Arc::ptr_eq(service, &services[0]));
    }
}

/// M2: imports are created before the importer, from left to right.
#[tokio::test]
async fn m2_a_creation_order() {
    let log = Log::new();
    let setup = Setup::new(|_, _| {}).hooks(&log);
    let app = create::<Node<'R', (Arc<Node<'A'>>, Arc<Node<'B'>>)>>(setup).await;
    assert_eq!(log.events(), ["A create", "B create", "R create"]);
    drop(app);
}

/// Module that cannot be created.
struct Broken;

impl Module for Broken {
    type Imports = ();

    /// Always fails.
    async fn create((): ()) -> Result<Self> {
        Err(InternalServerErrorException::new("no database").into())
    }
}

/// M3: creation stops at the first error, which names the module. Modules created before are dropped and
/// no lifecycle hook runs.
#[tokio::test]
async fn m3_a_failed_creation() {
    let log = Log::new();
    let setup = Setup::new(|_, _| {}).hooks(&log);
    let result = create::<Node<'R', (Arc<Node<'A'>>, Arc<Broken>)>>(setup).await;
    let error = result.err().unwrap();
    assert!(
        matches!(&error, AppError::Module { module: "Broken", source, .. } if source.to_string() == "no database"),
        "{error:?}"
    );
    assert_eq!(log.events(), ["A create", "A drop"]);
}

/// Module exporting a provider that has an init hook.
struct HookedModule(Arc<Hooked>);

/// Provider counting its init hook.
struct Hooked(AtomicUsize);

impl OnModuleInit for Hooked {
    /// Counts the call.
    async fn on_module_init(&self) -> Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

impl Module for HookedModule {
    type Imports = ();

    /// Creates the provider.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(Arc::new(Hooked(AtomicUsize::new(0)))))
    }

    /// Registers the hook.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.on_module_init(&self.0);
    }
}

impl Export<Hooked> for HookedModule {
    /// Hands out the provider.
    fn export(&self) -> Arc<Hooked> {
        self.0.clone()
    }
}

/// F1: an application context is already initialized and gives access to exported providers.
/// NestJS: `createApplicationContext` in `packages/core/nest-factory.ts`.
#[tokio::test]
async fn f1_a_application_context() {
    let context = Factory::create_application_context::<HookedModule>().await;
    let hooked: Arc<Hooked> = context.unwrap().get();
    assert_eq!(hooked.0.load(Ordering::SeqCst), 1);
}

/// F1: the request service does not exist before `init`.
#[tokio::test]
async fn f1_b_service_before_init() {
    let app = app(ControllerBuilder::new("")).await;
    let error = app.get_http_service().unwrap_err();
    assert!(matches!(error, AppError::NotInitialized), "{error:?}");
}

/// F1: `listen` accepts an untyped port literal. Compiling is the test: the future is never polled.
#[tokio::test]
async fn f1_c_port_literal() {
    let app = app(ControllerBuilder::new("")).await;
    drop(app.listen(3000));
}

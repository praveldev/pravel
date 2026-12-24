//! Modules whose content is chosen by each test.

use std::{
    marker::PhantomData,
    sync::{Arc, Mutex},
};

use axum::Router;
use pravel::{ModuleImports, prelude::*};
use tokio::sync::Semaphore;

use crate::{Log, TestController};

tokio::task_local! {
    /// What the modules being created should do. `Module::create` has no other way to receive it.
    static SETUP: Setup;
}

/// Function declaring the content of the module with the given name.
type Configure = Box<dyn FnMut(char, &mut ModuleBuilder) + Send>;

/// Instructions for every [`Node`] of one application.
#[derive(Clone)]
pub struct Setup {
    hooks: Log,
    configure: Arc<Mutex<Configure>>,
    failing: Option<&'static str>,
}

impl Setup {
    /// Declares module content. `configure` is called for each module, with its name, after the module
    /// has registered its own hooks.
    pub fn new(configure: impl FnMut(char, &mut ModuleBuilder) + Send + 'static) -> Self {
        Self {
            hooks: Log::new(),
            configure: Arc::new(Mutex::new(Box::new(configure))),
            failing: None,
        }
    }

    /// Records creation, hooks and destruction of the modules in `log`.
    pub fn hooks(self, log: &Log) -> Self {
        Self {
            hooks: log.clone(),
            ..self
        }
    }

    /// Makes one event fail, such as `B create` or `C on_module_init`.
    pub fn failing(self, event: &'static str) -> Self {
        Self {
            failing: Some(event),
            ..self
        }
    }
}

/// Lets a test observe that a hook was reached, and decide when it continues.
#[derive(Clone)]
pub struct Gate {
    reached: Arc<Semaphore>,
    opened: Arc<Semaphore>,
}

impl Default for Gate {
    /// Creates a closed gate.
    fn default() -> Self {
        let closed = || Arc::new(Semaphore::new(0));
        Self {
            reached: closed(),
            opened: closed(),
        }
    }
}

impl Gate {
    /// Reports that the gate was reached, then waits until it is opened.
    pub async fn pass(&self) {
        self.reached.add_permits(1);
        self.opened().await;
    }

    /// Waits until `count` tasks have reached the gate since the last call.
    pub async fn reached(&self, count: u32) {
        let permits = self.reached.acquire_many(count);
        crate::within("gate reached", permits)
            .await
            .unwrap()
            .forget();
    }

    /// Waits until the gate is opened, without reporting anything.
    pub async fn opened(&self) {
        self.opened.acquire().await.unwrap().forget();
    }

    /// Lets `count` tasks continue.
    pub fn open(&self, count: usize) {
        self.opened.add_permits(count);
    }
}

/// Provider that records its lifecycle hooks as `<name> <hook>`.
pub struct Provider {
    name: String,
    log: Log,
    failing: Option<&'static str>,
    gate: Option<(&'static str, Gate)>,
}

impl Provider {
    /// Creates a provider that records in `log`.
    pub fn new(name: impl Into<String>, log: &Log) -> Self {
        Self {
            name: name.into(),
            log: log.clone(),
            failing: None,
            gate: None,
        }
    }

    /// Makes one event fail after recording it.
    pub fn failing(self, event: &'static str) -> Self {
        Self {
            failing: Some(event),
            ..self
        }
    }

    /// Makes one hook wait at `gate` after recording it.
    pub fn gate(self, hook: &'static str, gate: &Gate) -> Self {
        Self {
            gate: Some((hook, gate.clone())),
            ..self
        }
    }

    /// Schedules all five hooks.
    pub fn register(self, module: &mut ModuleBuilder) {
        register_all(&Arc::new(self), module);
    }

    /// Records a hook. Fails when the test asked for it.
    async fn run(&self, hook: &'static str, signal: Option<ShutdownSignal>) -> Result<()> {
        let event = format!("{} {hook}", self.name);
        match signal {
            Some(signal) => self.log.push(format!("{event} {signal:?}")),
            None => self.log.push(event.clone()),
        }
        if let Some((_, gate)) = self.gate.as_ref().filter(|(name, _)| *name == hook) {
            gate.pass().await;
        }
        if self.failing == Some(event.as_str()) {
            return Err(InternalServerErrorException::new(event).into());
        }
        Ok(())
    }
}

/// Schedules the five hooks of a target.
fn register_all<T>(target: &Arc<T>, module: &mut ModuleBuilder)
where
    T: OnModuleInit
        + OnApplicationBootstrap
        + OnModuleDestroy
        + BeforeApplicationShutdown
        + OnApplicationShutdown,
{
    module
        .on_module_init(target)
        .on_application_bootstrap(target)
        .on_module_destroy(target)
        .before_application_shutdown(target)
        .on_application_shutdown(target);
}

/// Implements the five hooks for a type by recording them through a [`Provider`].
macro_rules! record_hooks {
    ([$($generics:tt)*] $type:ty, |$this:ident| $provider:expr) => {
        impl<$($generics)*> OnModuleInit for $type {
            /// Records the hook. Fails when the test asked for it.
            async fn on_module_init(&self) -> Result<()> {
                let $this = self;
                $provider.run("on_module_init", None).await
            }
        }
        impl<$($generics)*> OnApplicationBootstrap for $type {
            /// Records the hook. Fails when the test asked for it.
            async fn on_application_bootstrap(&self) -> Result<()> {
                let $this = self;
                $provider.run("on_application_bootstrap", None).await
            }
        }
        impl<$($generics)*> OnModuleDestroy for $type {
            /// Records the hook. Fails when the test asked for it.
            async fn on_module_destroy(&self) -> Result<()> {
                let $this = self;
                $provider.run("on_module_destroy", None).await
            }
        }
        impl<$($generics)*> BeforeApplicationShutdown for $type {
            /// Records the hook and the signal. Fails when the test asked for it.
            async fn before_application_shutdown(&self, signal: Option<ShutdownSignal>) -> Result<()> {
                let $this = self;
                $provider.run("before_application_shutdown", signal).await
            }
        }
        impl<$($generics)*> OnApplicationShutdown for $type {
            /// Records the hook and the signal. Fails when the test asked for it.
            async fn on_application_shutdown(&self, signal: Option<ShutdownSignal>) -> Result<()> {
                let $this = self;
                $provider.run("on_application_shutdown", signal).await
            }
        }
    };
}

record_hooks!([] Provider, |this| this);
record_hooks!([const NAME: char, I: ModuleImports] Node<NAME, I>, |this| this.provider);

/// Module named `NAME` importing `I`. Each combination is a distinct module type.
pub struct Node<const NAME: char, I = ()> {
    provider: Provider,
    setup: Setup,
    imports: PhantomData<fn() -> I>,
}

impl<const NAME: char, I: ModuleImports> Module for Node<NAME, I> {
    type Imports = I;

    /// Records `<name> create`. Fails when the test asked for it.
    async fn create(_imports: I) -> Result<Self> {
        let setup = SETUP.get();
        let mut provider = Provider::new(NAME, &setup.hooks);
        provider.failing = setup.failing;
        provider.run("create", None).await?;
        Ok(Self {
            provider,
            setup,
            imports: PhantomData,
        })
    }

    /// Registers the module's own hooks, then whatever the test declares.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        register_all(self, module);
        (self.setup.configure.lock().unwrap())(NAME, module);
    }
}

impl<const NAME: char, I> Drop for Node<NAME, I> {
    /// Records `<name> drop`.
    fn drop(&mut self) {
        self.setup.hooks.push(format!("{NAME} drop"));
    }
}

/// Creates an application whose nodes follow `setup`. Fails when a module fails to build.
pub async fn create<M: Module>(setup: Setup) -> Result<App<M, AxumAdapter>, AppError> {
    SETUP.scope(setup, Factory::create::<M>()).await
}

/// Runs `future`, which creates an application of any kind, with nodes that follow `setup`.
pub async fn create_with<T>(setup: Setup, future: impl Future<Output = T>) -> T {
    SETUP.scope(setup, future).await
}

/// Creates an application context whose nodes follow `setup`. Fails when a module or an init hook fails.
pub async fn create_context<M: Module>(setup: Setup) -> Result<ApplicationContext<M>, AppError> {
    SETUP
        .scope(setup, Factory::create_application_context::<M>())
        .await
}

/// Creates an application with one module and one controller. It is not initialized.
pub async fn app(routes: ControllerBuilder<TestController>) -> App<Node<'R'>, AxumAdapter> {
    let mut routes = Some(routes);
    let setup = Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes);
        }
    });
    create(setup).await.unwrap()
}

/// Creates and initializes an application with one controller. Returns its request service.
pub async fn router(routes: ControllerBuilder<TestController>) -> Router {
    start(&mut app(routes).await).await
}

/// Initializes an application. Returns its request service.
pub async fn start<M: Module>(app: &mut App<M, AxumAdapter>) -> Router {
    app.init().await.unwrap();
    app.get_http_service().unwrap()
}

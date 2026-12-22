//! What a module declares besides its providers.

use std::{
    any::TypeId,
    future::Future,
    sync::{Arc, Mutex, PoisonError},
};

use pravel_common::{
    BeforeApplicationShutdown, BoxFuture, CanActivate, ExceptionFilter, Interceptor,
    OnApplicationBootstrap, OnApplicationShutdown, OnModuleDestroy, OnModuleInit, PipeTransform,
    Result, ShutdownSignal, Value,
};

use crate::{
    ConnectedServer, Controller, Module, RouteTree,
    controller::BoundController,
    discovery::{Collector, Item},
    middleware::Binding,
    module_name,
    pipeline::Enhancers,
};

/// Lifecycle phases, in execution order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    ModuleInit,
    ApplicationBootstrap,
    ModuleDestroy,
    BeforeShutdown,
    ApplicationShutdown,
}

impl Phase {
    /// Returns the name of the hook method.
    pub(crate) fn hook_name(self) -> &'static str {
        match self {
            Self::ModuleInit => "on_module_init",
            Self::ApplicationBootstrap => "on_application_bootstrap",
            Self::ModuleDestroy => "on_module_destroy",
            Self::BeforeShutdown => "before_application_shutdown",
            Self::ApplicationShutdown => "on_application_shutdown",
        }
    }
}

/// Erased call of one hook on one provider.
type HookCall = Box<dyn Fn(Option<ShutdownSignal>) -> BoxFuture<'static, Result<()>> + Send + Sync>;

/// A scheduled hook.
struct Hook {
    phase: Phase,
    /// Whether the target is the module itself, which runs last.
    on_module: bool,
    /// Type and address of the target. `call` keeps the target alive, so the address is not reused.
    target: (TypeId, usize),
    call: HookCall,
}

/// Collects a module's controllers, global components and lifecycle hooks, the rest of `@Module()`.
///
/// Scheduling the same hook of the same instance again has no effect, so a shared enhancer runs its hooks once.
pub struct ModuleBuilder {
    name: &'static str,
    type_id: TypeId,
    pub(crate) controllers: Vec<BoundController>,
    pub(crate) globals: Enhancers,
    /// Middleware bound by `apply`, in declaration order.
    pub(crate) bindings: Vec<Binding>,
    /// Module paths recorded by a `RouterModule`.
    pub(crate) route_trees: Vec<RouteTree>,
    hooks: Vec<Hook>,
    /// Servers connected by `connect`, which `App::initialize` takes.
    ///
    /// Only methods that take `&mut self` touch it. The mutex is there because `ConnectedServer` is `Send` only and
    /// the application must stay `Sync`; it is never locked.
    servers: Mutex<Vec<Box<dyn ConnectedServer>>>,
    /// What the instances of the module offer, in the order of `discover`.
    pub(crate) discovered: Vec<Item>,
    /// Type and address of the instances that `discover` has seen.
    pub(crate) discovered_from: Vec<(TypeId, usize)>,
    /// What the module asks for with `collect`.
    pub(crate) collectors: Vec<Collector>,
}

impl ModuleBuilder {
    /// Creates an empty declaration for the module `M`.
    pub(crate) fn new<M: Module>() -> Self {
        Self {
            name: module_name::<M>(),
            type_id: TypeId::of::<M>(),
            controllers: Vec::new(),
            globals: Enhancers::default(),
            bindings: Vec::new(),
            route_trees: Vec::new(),
            hooks: Vec::new(),
            servers: Mutex::new(Vec::new()),
            discovered: Vec::new(),
            discovered_from: Vec::new(),
            collectors: Vec::new(),
        }
    }

    /// Returns the name of the module.
    pub(crate) fn name(&self) -> &'static str {
        self.name
    }

    /// Returns the type of the module.
    pub(crate) fn type_id(&self) -> TypeId {
        self.type_id
    }

    /// Registers a controller with the enhancers its routes need (`controllers`). Without this call it has no routes.
    /// Also registers the hooks scheduled by [`Controller::configure`].
    pub fn controller<C: Controller>(
        &mut self,
        controller: &Arc<C>,
        injectables: C::Injectables,
    ) -> &mut Self {
        #[cfg(feature = "__testing")]
        crate::overrides::record(controller);
        C::configure(&injectables, self);
        self.controllers
            .push(C::routes(injectables).bind(controller));
        self
    }

    /// Adds a server that starts and stops with the application, as `App::connect` does from `main`. A module calls
    /// it in `configure`, so that importing the module is enough. An application context
    /// (`create_application_context`) serves nothing and ignores it. NestJS has no counterpart: a module there
    /// starts work from a lifecycle hook.
    pub fn connect<S: ConnectedServer>(&mut self, server: S) -> &mut Self {
        self.servers_mut().push(Box::new(server));
        self
    }

    /// Returns the servers of the module for `&mut` access, which nothing else can hold. Poison is ignored: the
    /// content stays usable.
    fn servers_mut(&mut self) -> &mut Vec<Box<dyn ConnectedServer>> {
        self.servers
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells whether the module connected a server.
    pub(crate) fn has_servers(&mut self) -> bool {
        !self.servers_mut().is_empty()
    }

    /// Takes the servers of the module, in the order of `connect`.
    pub(crate) fn take_servers(&mut self) -> Vec<Box<dyn ConnectedServer>> {
        std::mem::take(self.servers_mut())
    }

    /// Registers a global guard that has dependencies (`APP_GUARD`).
    pub fn app_guard<G: CanActivate>(&mut self, guard: G) -> &mut Self {
        self.globals.add_guard(guard);
        self
    }

    /// Registers a global interceptor that has dependencies (`APP_INTERCEPTOR`).
    pub fn app_interceptor<I: Interceptor>(&mut self, interceptor: I) -> &mut Self {
        self.globals.add_interceptor(interceptor);
        self
    }

    /// Registers a global pipe that has dependencies (`APP_PIPE`).
    pub fn app_pipe<P: PipeTransform<Value, Output = Value>>(&mut self, pipe: P) -> &mut Self {
        self.globals.add_pipe(pipe);
        self
    }

    /// Registers a global filter that has dependencies (`APP_FILTER`).
    pub fn app_filter<F: ExceptionFilter>(&mut self, filter: F) -> &mut Self {
        self.globals.add_filter(filter);
        self
    }

    /// Schedules `on_module_init` for a provider or for the module itself.
    pub fn on_module_init<T: OnModuleInit>(&mut self, target: &Arc<T>) -> &mut Self {
        self.hook(Phase::ModuleInit, target, |target, _| async move {
            target.on_module_init().await
        })
    }

    /// Schedules `on_application_bootstrap` for a provider or for the module itself.
    pub fn on_application_bootstrap<T: OnApplicationBootstrap>(
        &mut self,
        target: &Arc<T>,
    ) -> &mut Self {
        self.hook(
            Phase::ApplicationBootstrap,
            target,
            |target, _| async move { target.on_application_bootstrap().await },
        )
    }

    /// Schedules `on_module_destroy` for a provider or for the module itself.
    pub fn on_module_destroy<T: OnModuleDestroy>(&mut self, target: &Arc<T>) -> &mut Self {
        self.hook(Phase::ModuleDestroy, target, |target, _| async move {
            target.on_module_destroy().await
        })
    }

    /// Schedules `before_application_shutdown` for a provider or for the module itself.
    pub fn before_application_shutdown<T: BeforeApplicationShutdown>(
        &mut self,
        target: &Arc<T>,
    ) -> &mut Self {
        self.hook(Phase::BeforeShutdown, target, |target, signal| async move {
            target.before_application_shutdown(signal).await
        })
    }

    /// Schedules `on_application_shutdown` for a provider or for the module itself.
    pub fn on_application_shutdown<T: OnApplicationShutdown>(
        &mut self,
        target: &Arc<T>,
    ) -> &mut Self {
        self.hook(
            Phase::ApplicationShutdown,
            target,
            |target, signal| async move { target.on_application_shutdown(signal).await },
        )
    }

    /// Erases a hook and stores it, unless the same target already has it: a shared enhancer is registered by
    /// every controller that uses it.
    fn hook<T, F, Fut>(&mut self, phase: Phase, target: &Arc<T>, run: F) -> &mut Self
    where
        T: Send + Sync + 'static,
        F: Fn(Arc<T>, Option<ShutdownSignal>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        #[cfg(feature = "__testing")]
        if crate::overrides::is_replaced_enhancer::<T>() {
            return self;
        }
        let id = (TypeId::of::<T>(), Arc::as_ptr(target).addr());
        let is_same = |hook: &Hook| hook.phase == phase && hook.target == id;
        if self.hooks.iter().any(is_same) {
            return self;
        }
        let target = target.clone();
        self.hooks.push(Hook {
            phase,
            target: id,
            on_module: TypeId::of::<T>() == self.type_id,
            call: Box::new(move |signal| Box::pin(run(target.clone(), signal))),
        });
        self
    }

    /// Returns the hooks of an init phase: registration order, the module itself last.
    pub(crate) fn init_hooks(&self, phase: Phase) -> impl Iterator<Item = &HookCall> {
        let providers = self.hooks_of(phase, false);
        providers.chain(self.hooks_of(phase, true))
    }

    /// Returns the hooks of a shutdown phase: reverse registration order, the module itself still last.
    pub(crate) fn shutdown_hooks(&self, phase: Phase) -> impl Iterator<Item = &HookCall> {
        let providers = self.hooks_of(phase, false).rev();
        providers.chain(self.hooks_of(phase, true))
    }

    /// Selects hooks by phase and by whether they target the module itself.
    fn hooks_of(
        &self,
        phase: Phase,
        on_module: bool,
    ) -> impl DoubleEndedIterator<Item = &HookCall> {
        self.hooks
            .iter()
            .filter(move |hook| hook.phase == phase && hook.on_module == on_module)
            .map(|hook| &hook.call)
    }
}

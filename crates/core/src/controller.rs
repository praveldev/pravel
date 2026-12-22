//! Controllers in macro-free form.

use std::{any::TypeId, sync::Arc};

use pravel_common::{
    CanActivate, ClassInfo, ExceptionFilter, Interceptor, Metadata, MetadataKey, PipeTransform,
    Value,
};

use crate::{
    Decorators, ModuleBuilder, Route, Version, pipeline::Enhancers, route::BoundRoute,
    short_type_name,
};

/// A controller (`@Controller()`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a controller",
    note = "put `#[controller(\"path\")]` on its `impl` block"
)]
pub trait Controller: Send + Sync + Sized + 'static {
    /// Enhancers with dependencies, supplied by the owning module. Use `()` when there are none.
    type Injectables;

    /// Describes the controller's routes. Called once at startup.
    fn routes(injectables: Self::Injectables) -> ControllerBuilder<Self>;

    /// Registers the lifecycle hooks of the enhancers. Called by `ModuleBuilder::controller`.
    /// Does nothing by default.
    ///
    /// `#[controller]` writes it. A hand-written controller has to register the hooks of its enhancers here, for
    /// example `module.on_module_init(&injectables.0)`, even when a `#[module]` creates them: otherwise they never run.
    fn configure(injectables: &Self::Injectables, module: &mut ModuleBuilder) {
        let _ = (injectables, module);
    }
}

/// Declares a controller's path, enhancers and routes: the class-level decorators.
pub struct ControllerBuilder<C> {
    path: String,
    enhancers: Enhancers,
    metadata: Metadata,
    version: Option<Version>,
    routes: Vec<Route<C>>,
}

/// A controller whose routes are attached to an instance.
pub(crate) struct BoundController {
    pub(crate) path: String,
    pub(crate) enhancers: Enhancers,
    pub(crate) class: Arc<ClassInfo>,
    /// The type of the controller, which a middleware binding names.
    pub(crate) type_id: TypeId,
    pub(crate) version: Option<Version>,
    pub(crate) routes: Vec<BoundRoute>,
}

impl<C: Controller> ControllerBuilder<C> {
    /// Starts a controller at `path` (`@Controller(path)`). An empty path mounts it at the root.
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            enhancers: Enhancers::default(),
            metadata: Metadata::new(),
            version: None,
            routes: Vec::new(),
        }
    }

    /// Adds a controller-level guard (`@UseGuards`).
    pub fn use_guards<G: CanActivate>(mut self, guard: G) -> Self {
        self.enhancers.add_guard(guard);
        self
    }

    /// Adds a controller-level interceptor (`@UseInterceptors`).
    pub fn use_interceptors<I: Interceptor>(mut self, interceptor: I) -> Self {
        self.enhancers.add_interceptor(interceptor);
        self
    }

    /// Adds a controller-level pipe (`@UsePipes`).
    pub fn use_pipes<P: PipeTransform<Value, Output = Value>>(mut self, pipe: P) -> Self {
        self.enhancers.add_pipe(pipe);
        self
    }

    /// Adds a controller-level exception filter (`@UseFilters`).
    pub fn use_filters<F: ExceptionFilter>(mut self, filter: F) -> Self {
        self.enhancers.add_filter(filter);
        self
    }

    /// Attaches metadata readable through `ctx.get_class()` (`@SetMetadata`).
    pub fn set_metadata<T: Send + Sync + 'static>(
        mut self,
        key: &MetadataKey<T>,
        value: T,
    ) -> Self {
        self.metadata.insert(key, value);
        self
    }

    /// Applies a set of decorators to the controller (`applyDecorators`): its enhancers go after those added so far,
    /// its metadata replaces values with the same key.
    pub fn apply(mut self, decorators: Decorators) -> Self {
        self.enhancers.append(decorators.enhancers);
        self.metadata.merge(decorators.metadata);
        self
    }

    /// Sets the version of every route of the controller (`@Controller({ version })`).
    pub fn version(mut self, version: impl Into<Version>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Adds a route.
    pub fn route(mut self, route: Route<C>) -> Self {
        self.routes.push(route);
        self
    }

    /// Attaches every route to a controller instance.
    pub(crate) fn bind(self, controller: &Arc<C>) -> BoundController {
        let routes = self.routes.into_iter().map(|route| route.bind(controller));
        BoundController {
            routes: routes.collect(),
            path: self.path,
            enhancers: self.enhancers,
            type_id: TypeId::of::<C>(),
            version: self.version,
            class: Arc::new(
                ClassInfo::new(short_type_name::<C>(), self.metadata)
                    .with_type_name(std::any::type_name::<C>()),
            ),
        }
    }
}

//! Custom decorators: enhancers and metadata applied together to a controller or a route.

use pravel_common::{
    CanActivate, ExceptionFilter, Interceptor, Metadata, MetadataKey, PipeTransform, Value,
};

use crate::pipeline::Enhancers;

/// Enhancers and metadata applied together to a controller or a route (`applyDecorators`). A custom decorator is a
/// function that returns one, such as `roles(&[Role::Admin])`.
///
/// Apply it with `ControllerBuilder::apply` or `RouteBuilder::apply`. A guard that needs providers does not belong
/// here: register it with `APP_GUARD` and read the decorator's metadata through `Reflector`.
#[derive(Default)]
pub struct Decorators {
    pub(crate) enhancers: Enhancers,
    pub(crate) metadata: Metadata,
}

impl Decorators {
    /// Creates an empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a guard (`UseGuards` inside `applyDecorators`).
    pub fn use_guards<G: CanActivate>(mut self, guard: G) -> Self {
        self.enhancers.add_guard(guard);
        self
    }

    /// Adds an interceptor (`UseInterceptors` inside `applyDecorators`).
    pub fn use_interceptors<I: Interceptor>(mut self, interceptor: I) -> Self {
        self.enhancers.add_interceptor(interceptor);
        self
    }

    /// Adds a pipe (`UsePipes` inside `applyDecorators`).
    pub fn use_pipes<P: PipeTransform<Value, Output = Value>>(mut self, pipe: P) -> Self {
        self.enhancers.add_pipe(pipe);
        self
    }

    /// Adds an exception filter (`UseFilters` inside `applyDecorators`).
    pub fn use_filters<F: ExceptionFilter>(mut self, filter: F) -> Self {
        self.enhancers.add_filter(filter);
        self
    }

    /// Attaches metadata (`SetMetadata`). A later value for the same key replaces an earlier one.
    pub fn set_metadata<T: Send + Sync + 'static>(
        mut self,
        key: &MetadataKey<T>,
        value: T,
    ) -> Self {
        self.metadata.insert(key, value);
        self
    }

    /// Adds a value to the list under `key` (`Metadata::push`). A later value goes after an earlier one, also across
    /// `apply`.
    pub fn push_metadata<T: Send + Sync + 'static>(
        mut self,
        key: &MetadataKey<Vec<T>>,
        value: T,
    ) -> Self {
        self.metadata.push(key, value);
        self
    }

    /// Appends another set, in order (`applyDecorators` inside `applyDecorators`). Its enhancers go after the ones
    /// added so far; its metadata replaces values with the same key.
    pub fn apply(mut self, other: Decorators) -> Self {
        self.enhancers.append(other.enhancers);
        self.metadata.merge(other.metadata);
        self
    }
}

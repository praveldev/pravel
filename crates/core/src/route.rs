//! Routes in macro-free form.

use std::{any::Any, sync::Arc};

use pravel_common::{
    CanActivate, ContextType, ExceptionFilter, HandlerInfo, Interceptor, Metadata, MetadataKey,
    Method, PipeTransform, StatusCode, Value,
};

use crate::{
    Controller, Decorators, Handler, HandlerTypes, ParamSources, TypeDescription, Version,
    handler::Endpoint,
    pipeline::{Enhancers, ErasedEndpoint},
    short_type_name,
};

/// Declares a route: what starts it, its enhancers and its arguments.
///
/// `K` tells what starts the route: an HTTP request ([`HttpTrigger`], the default) or something of another
/// transport ([`TransportTrigger`]).
pub struct RouteBuilder<P, K = HttpTrigger> {
    trigger: K,
    name: Option<&'static str>,
    enhancers: Enhancers,
    metadata: Metadata,
    params: P,
    known: Vec<TypeDescription>,
    comment: Option<&'static str>,
}

/// An HTTP method and path. Created by `RouteBuilder::get` and the like.
pub struct HttpTrigger {
    /// `None` for a route that answers every method (`RouteBuilder::all`).
    method: Option<Method>,
    path: String,
    status: Option<StatusCode>,
    version: Option<Version>,
}

/// What starts a route of another transport. Created by [`RouteBuilder::for_transport`].
pub struct TransportTrigger {
    context: ContextType,
    binding: Arc<dyn Any + Send + Sync>,
}

/// Private building blocks of the sealed trait.
mod sealed {
    use super::Trigger;

    /// Keeps [`super::RouteTrigger`] closed to this crate.
    pub trait Sealed {
        /// Turns the trigger into what the compiler of routes reads.
        fn into_trigger(self) -> Trigger;
    }
}

/// Implemented by [`HttpTrigger`] and [`TransportTrigger`]. Sealed.
pub trait RouteTrigger: sealed::Sealed + Send + 'static {}

impl sealed::Sealed for HttpTrigger {
    /// Applies the default status of the method: 201 for POST, 200 otherwise.
    fn into_trigger(self) -> Trigger {
        let default = match self.method {
            Some(Method::POST) => StatusCode::CREATED,
            _ => StatusCode::OK,
        };
        Trigger::Http(HttpRoute {
            method: self.method,
            path: self.path,
            status: self.status.unwrap_or(default),
            version: self.version,
        })
    }
}

impl sealed::Sealed for TransportTrigger {
    /// Keeps the context type and the binding.
    fn into_trigger(self) -> Trigger {
        Trigger::Transport {
            context: self.context,
            binding: self.binding,
        }
    }
}

impl RouteTrigger for HttpTrigger {}
impl RouteTrigger for TransportTrigger {}

/// What starts a finished route. Public only so that the sealed trait can name it; the module is private.
pub enum Trigger {
    /// An HTTP request.
    Http(HttpRoute),
    /// Something of another transport.
    Transport {
        /// The kind of context its handlers run in.
        context: ContextType,
        /// What the transport listens to, found again by type.
        binding: Arc<dyn Any + Send + Sync>,
    },
}

/// Method, path and status of an HTTP route.
pub struct HttpRoute {
    /// `None` for a route that answers every method.
    pub(crate) method: Option<Method>,
    pub(crate) path: String,
    pub(crate) status: StatusCode,
    pub(crate) version: Option<Version>,
}

/// A finished route of the controller `C`, ready for `ControllerBuilder::route`.
pub struct Route<C> {
    route: RouteParts,
    endpoint: Box<dyn FnOnce(Arc<C>) -> Arc<dyn ErasedEndpoint> + Send>,
}

/// Everything about a route except what it runs.
pub(crate) struct RouteParts {
    pub(crate) trigger: Trigger,
    pub(crate) enhancers: Enhancers,
    pub(crate) handler: Arc<HandlerInfo>,
    /// Path parameters read by the handler arguments.
    pub(crate) path_params: Vec<String>,
    /// Kinds of context the handler arguments read, checked at `init` against the kind the route runs in.
    pub(crate) contexts: Vec<ContextType>,
    /// What the types of the handler say about it.
    pub(crate) types: Arc<HandlerTypes>,
}

/// A route attached to a controller instance.
pub(crate) struct BoundRoute {
    pub(crate) parts: RouteParts,
    pub(crate) endpoint: Arc<dyn ErasedEndpoint>,
}

impl<C> Route<C> {
    /// Attaches the route to a controller instance.
    pub(crate) fn bind(self, controller: &Arc<C>) -> BoundRoute {
        BoundRoute {
            parts: self.route,
            endpoint: (self.endpoint)(controller.clone()),
        }
    }
}

impl RouteBuilder<(), HttpTrigger> {
    /// Starts a GET route (`@Get`). Paths use NestJS syntax: `:id`, and `*rest` as the last segment.
    pub fn get(path: &str) -> Self {
        Self::http(Method::GET, path)
    }

    /// Starts a POST route (`@Post`), whose default status is 201.
    pub fn post(path: &str) -> Self {
        Self::http(Method::POST, path)
    }

    /// Starts a PUT route (`@Put`).
    pub fn put(path: &str) -> Self {
        Self::http(Method::PUT, path)
    }

    /// Starts a PATCH route (`@Patch`).
    pub fn patch(path: &str) -> Self {
        Self::http(Method::PATCH, path)
    }

    /// Starts a DELETE route (`@Delete`).
    pub fn delete(path: &str) -> Self {
        Self::http(Method::DELETE, path)
    }

    /// Starts an OPTIONS route (`@Options`).
    pub fn options(path: &str) -> Self {
        Self::http(Method::OPTIONS, path)
    }

    /// Starts a HEAD route (`@Head`). It wins over the HEAD answer of a GET route on the same path.
    pub fn head(path: &str) -> Self {
        Self::http(Method::HEAD, path)
    }

    /// Starts a route for every method (`@All`): GET, HEAD, POST, PUT, DELETE, PATCH and OPTIONS. A route of one
    /// method on the same path wins for that method. The default status is 200 for all of them.
    pub fn all(path: &str) -> Self {
        Self::with_path(None, path)
    }

    /// Starts an HTTP route of one method without arguments.
    fn http(method: Method, path: &str) -> Self {
        Self::with_path(Some(method), path)
    }

    /// Starts an HTTP route without arguments.
    fn with_path(method: Option<Method>, path: &str) -> Self {
        Self::with_trigger(HttpTrigger {
            method,
            path: path.to_owned(),
            status: None,
            version: None,
        })
    }
}

impl RouteBuilder<(), TransportTrigger> {
    /// Starts a route for a transport other than HTTP. `binding` says what it listens to, such as a message
    /// pattern. Meant for transport crates; NestJS has no counterpart, its decorators store this in metadata.
    pub fn for_transport<B: Send + Sync + 'static>(context: ContextType, binding: B) -> Self {
        Self::with_trigger(TransportTrigger {
            context,
            binding: Arc::new(binding),
        })
    }
}

impl<K: RouteTrigger> RouteBuilder<(), K> {
    /// Starts a route without arguments.
    fn with_trigger(trigger: K) -> Self {
        Self {
            trigger,
            name: None,
            enhancers: Enhancers::default(),
            metadata: Metadata::new(),
            params: (),
            known: Vec::new(),
            comment: None,
        }
    }

    /// Declares the handler arguments, in order (`@Param`, `@Body` and similar).
    pub fn params<P: ParamSources>(self, params: P) -> RouteBuilder<P, K> {
        RouteBuilder {
            trigger: self.trigger,
            name: self.name,
            enhancers: self.enhancers,
            metadata: self.metadata,
            params,
            known: self.known,
            comment: self.comment,
        }
    }
}

impl<P: ParamSources, K: RouteTrigger> RouteBuilder<P, K> {
    /// Adds a method-level guard (`@UseGuards`).
    pub fn use_guards<G: CanActivate>(mut self, guard: G) -> Self {
        self.enhancers.add_guard(guard);
        self
    }

    /// Adds a method-level interceptor (`@UseInterceptors`).
    pub fn use_interceptors<I: Interceptor>(mut self, interceptor: I) -> Self {
        self.enhancers.add_interceptor(interceptor);
        self
    }

    /// Adds a method-level pipe (`@UsePipes`).
    pub fn use_pipes<Q: PipeTransform<Value, Output = Value>>(mut self, pipe: Q) -> Self {
        self.enhancers.add_pipe(pipe);
        self
    }

    /// Adds a method-level exception filter (`@UseFilters`).
    pub fn use_filters<F: ExceptionFilter>(mut self, filter: F) -> Self {
        self.enhancers.add_filter(filter);
        self
    }

    /// Attaches metadata readable through `ctx.get_handler()` (`@SetMetadata`).
    pub fn set_metadata<T: Send + Sync + 'static>(
        mut self,
        key: &MetadataKey<T>,
        value: T,
    ) -> Self {
        self.metadata.insert(key, value);
        self
    }

    /// Applies a set of decorators to the route (`applyDecorators`), with the same rules as
    /// `ControllerBuilder::apply`: its enhancers go after those added so far, its metadata replaces values with the
    /// same key.
    pub fn apply(mut self, decorators: Decorators) -> Self {
        self.enhancers.append(decorators.enhancers);
        self.metadata.merge(decorators.metadata);
        self
    }

    /// Overrides the handler name reported by `ctx.get_handler()`. The default is the function name.
    /// Needed for closures, which have no name and are reported as `{{closure}}`.
    pub fn name(self, name: &'static str) -> Self {
        Self {
            name: Some(name),
            ..self
        }
    }

    /// Adds descriptions of types that the handler takes or returns, in any order. `#[controller]` writes it.
    pub fn types(mut self, types: impl IntoIterator<Item = TypeDescription>) -> Self {
        self.known.extend(types);
        self
    }

    /// Sets the text that documents the route. `#[controller]` passes the `///` of the method.
    pub fn comment(self, text: &'static str) -> Self {
        Self {
            comment: Some(text),
            ..self
        }
    }

    /// Finishes the route. Does not compile when the arguments do not match the declared params.
    pub fn handler<C: Controller, F: Handler<C, P::Output>>(self, handler: F) -> Route<C> {
        let name = self.name.unwrap_or_else(short_type_name::<F>);
        let params = self.params;
        let path_params = params.path_params().into_iter().map(str::to_owned);
        let contexts = params.context_types();
        let types = HandlerTypes {
            params: params.describe(),
            returns: handler.returns(),
            known: self.known,
            comment: self.comment,
        };
        Route {
            route: RouteParts {
                path_params: path_params.collect(),
                contexts,
                types: Arc::new(types),
                trigger: self.trigger.into_trigger(),
                enhancers: self.enhancers,
                handler: Arc::new(HandlerInfo::new(name, self.metadata)),
            },
            endpoint: Box::new(move |controller| {
                Arc::new(Endpoint {
                    controller,
                    params,
                    handler,
                })
            }),
        }
    }
}

impl<P: ParamSources> RouteBuilder<P, HttpTrigger> {
    /// Overrides the default success status (`@HttpCode`). Does not compile on a message handler.
    pub fn http_code(mut self, status: StatusCode) -> Self {
        self.trigger.status = Some(status);
        self
    }

    /// Sets the version of the route, overriding the controller's (`@Version()`). Does not compile on a message
    /// handler.
    pub fn version(mut self, version: impl Into<Version>) -> Self {
        self.trigger.version = Some(version.into());
        self
    }
}

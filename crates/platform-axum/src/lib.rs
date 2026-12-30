//! Axum platform for pravel, the counterpart of `@nestjs/platform-express`.

use std::{
    collections::{BTreeMap, HashMap, HashSet, btree_map::Entry},
    io,
    sync::{Arc, Mutex, PoisonError},
};

pub use axum;
use axum::{
    Router,
    body::HttpBody,
    extract::{FromRequestParts, RawPathParams, Request},
    http::Method,
    response::Response,
    routing::{MethodFilter, MethodRouter, any},
};
use pravel_common::{
    ArgumentsHost, BadRequestException, Body, BoxFuture, HttpException, HttpRequest, HttpResponse,
    StatusCode, default_exception_reply,
};
use pravel_core::{
    AppError, CompiledRoute, HttpAdapter, HttpRoutes, NotFoundHandler, Pipeline, ServeOptions,
};
use tokio::net::TcpListener;

/// Function applied to the finished router.
type RouterMap = Box<dyn FnOnce(Router) -> Router + Send>;

/// What answers the requests of a route.
enum Target {
    /// The only chain of the route.
    Chain(Arc<Pipeline>),
    /// A route that picks its chain for each request, by version.
    Route(CompiledRoute),
}

impl Target {
    /// Takes the chain of a route that has one, and the whole route otherwise.
    fn new(route: CompiledRoute) -> Self {
        match route.pipeline() {
            Some(chain) => Self::Chain(chain.clone()),
            None => Self::Route(route),
        }
    }
}

/// A plain Axum route added with [`AxumAdapter::add_route`].
struct ExtraRoute {
    path: String,
    method: Method,
    route: MethodRouter,
}

/// Serves a pravel application with Axum (`ExpressAdapter`).
#[derive(Default)]
pub struct AxumAdapter {
    /// Routes of other parts, such as a WebSocket upgrade, checked against those of the application.
    extra_routes: Mutex<Vec<ExtraRoute>>,
    /// Only `&mut self` methods and `build`, which consumes the adapter, touch it. The mutex is there so that
    /// the application is `Sync`; it is never locked.
    router_maps: Mutex<Vec<RouterMap>>,
}

impl AxumAdapter {
    /// Creates an adapter with no extra layers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a route that is not a controller route, such as the upgrade of a WebSocket gateway, to the paths of the
    /// application. `path` is written as for controllers (`:id`, `*rest`). `route` answers `method`: it is a
    /// `get(handler)` for `Method::GET`.
    ///
    /// Unlike a route merged with [`map_router`](Self::map_router), it is checked with the routes of the
    /// application when the application starts: a path that another route has for the same method, also with other
    /// parameter names, or that cannot live beside one (a parameter and a wildcard in one place), makes `init` fail
    /// with `InvalidRoute` instead of Axum panicking. A path used with other methods is shared, and a wildcard that
    /// covers the path does not clash: the more specific path wins, as for controllers.
    ///
    /// A path that does not start with `/`, which Axum would panic on, fails `init` with `InvalidRoute` as well.
    ///
    /// The global prefix does not apply: `path` is the full path, as with `@nestjs/platform-ws`, whose gateways
    /// ignore `setGlobalPrefix`. Middleware that matches the paths of the application does not see it either.
    pub fn add_route(&mut self, path: &str, method: Method, route: MethodRouter) -> &mut Self {
        self.extra_routes
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ExtraRoute {
                path: path.to_owned(),
                method,
                route,
            });
        self
    }

    /// Transforms the finished router: add Tower layers (`app.use()`, middleware) or merge plain Axum routes.
    /// Functions run in registration order.
    ///
    /// The router already has a fallback, so a merged router must not define another one, and merged routes
    /// must not repeat a path of the application: Axum panics in both cases.
    pub fn map_router(&mut self, f: impl FnOnce(Router) -> Router + Send + 'static) -> &mut Self {
        self.router_maps
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(f));
        self
    }
}

impl HttpAdapter for AxumAdapter {
    type Service = Router;

    /// Registers every route. Fails with `InvalidRoute` when two paths conflict.
    fn build(self, routes: HttpRoutes) -> Result<Router, AppError> {
        let HttpRoutes {
            routes,
            not_found,
            body_limit,
            ..
        } = routes;
        let fallback = move |request: Request| {
            let not_found = not_found.clone();
            async move { answer_not_found(&not_found, request, body_limit).await }
        };

        // `Router::route` panics on conflicting paths, so they are tried on this router first.
        let mut checker = matchit::Router::new();
        let mut paths: BTreeMap<String, MethodRouter> = BTreeMap::new();
        // The methods each path has, which `Router::route` would otherwise panic on.
        let mut taken: HashMap<String, HashSet<Method>> = HashMap::new();
        for route in routes {
            check_path(route.path()).map_err(|reason| invalid_route(&route, &reason))?;
            let (path, names) = axum_path(route.path());
            taken
                .entry(path.clone())
                .or_default()
                .insert(route.method().clone());
            let filter = MethodFilter::try_from(route.method().clone())
                .map_err(|error| invalid_route(&route, &error))?;
            let methods = match paths.entry(path) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    for variant in slash_variants(entry.key()) {
                        checker
                            .insert(variant, ())
                            .map_err(|error| invalid_route(&route, &error))?;
                    }
                    // Unlike `MethodRouter::fallback`, `any` adds no `Allow` header; neither does NestJS.
                    entry.insert(any(fallback.clone()))
                }
            };
            // One `Arc`, because Axum clones the handler, and with it the route, for every request. A route with one
            // handler runs its chain directly: the pick among handlers is an extra `async` layer that every request
            // would pay for.
            let (route, handler_names) = (Arc::new(Target::new(route)), names);
            let handler = move |request: Request| {
                let (route, names) = (route.clone(), handler_names.clone());
                async move {
                    let response = match convert(request, &names, body_limit).await {
                        (host, None) => match &*route {
                            Target::Chain(chain) => chain.dispatch_http(host).await,
                            Target::Route(route) => route.dispatch_http(host).await,
                        },
                        (host, Some(error)) => match &*route {
                            Target::Chain(chain) => chain.reject_http(host, error).await,
                            Target::Route(route) => route.reject_http(host, error).await,
                        },
                    };
                    into_axum(response)
                }
            };
            *methods = std::mem::take(methods).on(filter, handler);
        }

        let extras = self
            .extra_routes
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        for extra in extras {
            let clash = |reason: &dyn std::fmt::Display| {
                AppError::invalid_route(&extra.path, reason.to_string())
            };
            check_path(&extra.path).map_err(|reason| clash(&reason))?;
            let (path, _) = axum_path(&extra.path);
            let filter =
                MethodFilter::try_from(extra.method.clone()).map_err(|error| clash(&error))?;
            if !taken
                .entry(path.clone())
                .or_default()
                .insert(extra.method.clone())
            {
                let reason = format!("another route has {} here already", extra.method);
                return Err(clash(&reason));
            }
            let methods = match paths.entry(path) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    for variant in slash_variants(entry.key()) {
                        checker.insert(variant, ()).map_err(|error| clash(&error))?;
                    }
                    entry.insert(any(fallback.clone()))
                }
            };
            // Now as well: the `with_state` below does not reach the handlers behind `on_service`.
            let route = extra.route.with_state::<()>(());
            *methods = std::mem::take(methods).on_service(filter, route);
        }

        let mut router = Router::new();
        for (path, methods) in paths {
            for variant in slash_variants(&path) {
                router = router.route(&variant, methods.clone());
            }
        }
        router = router.fallback(fallback);
        let maps = self
            .router_maps
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let router = maps.into_iter().fold(router, |router, map| map(router));
        // Turns every handler into its route now. Without this Axum does so again for each request.
        Ok(router.with_state(()))
    }

    /// Refuses settings the adapter cannot use: a limit of 0 connections, and HTTPS without the feature `tls` or with
    /// an unusable certificate or key. Fails with `InvalidInput`, `InvalidData` or `Other`.
    fn check_serve_options(options: &ServeOptions) -> io::Result<()> {
        server::check_options(options)
    }

    /// Serves the router on hyper's HTTP/1 connections; every request runs in its own task, so a client
    /// disconnect does not cancel it. Fails on a server I/O error.
    async fn serve(
        service: Router,
        listener: TcpListener,
        options: ServeOptions,
        shutdown: BoxFuture<'static, ()>,
    ) -> io::Result<()> {
        server::serve(service, listener, options, shutdown).await
    }
}

/// Builds the default 500 response, for a request whose task panicked. The panic hook has already reported it.
pub(crate) fn internal_error() -> Response {
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    let exception = HttpException::new("Internal server error", status);
    let response = default_exception_reply(&exception.into()).into_http(status);
    into_axum(response.unwrap_or_else(|_| {
        // Only reachable if a JSON tree failed to serialize.
        let mut response = HttpResponse::default();
        *response.status_mut() = status;
        response
    }))
}

/// Describes a route Axum cannot register.
fn invalid_route(route: &CompiledRoute, error: &dyn std::fmt::Display) -> AppError {
    AppError::invalid_route(route.path(), error.to_string())
}

/// Refuses a path `Router::route` panics on: Axum wants every path to start with `/`, and has no empty one.
fn check_path(path: &str) -> Result<(), &'static str> {
    match path.starts_with('/') {
        true => Ok(()),
        false => Err("the path must start with `/`"),
    }
}

/// Converts a NestJS path to Axum syntax. Parameters are named by position (`p0`, `p1`), so routes of
/// different methods can use different names for the same path. Returns the original names in order.
fn axum_path(path: &str) -> (String, Arc<[Arc<str>]>) {
    let mut names: Vec<Arc<str>> = Vec::new();
    let segments: Vec<String> = path
        .split('/')
        .map(|segment| {
            let index = names.len();
            if let Some(name) = segment.strip_prefix(':') {
                names.push(name.into());
                format!("{{p{index}}}")
            } else if let Some(name) = segment.strip_prefix('*') {
                names.push(name.into());
                format!("{{*p{index}}}")
            } else {
                // Braces are literal in a NestJS path; Axum reads a single one as a capture.
                segment.replace('{', "{{").replace('}', "}}")
            }
        })
        .collect();
    (segments.join("/"), names.into())
}

/// Returns the path and its variant with a trailing slash. The root and wildcards have no variant.
fn slash_variants(path: &str) -> Vec<String> {
    let mut variants = vec![path.to_owned()];
    if path != "/" && !path.contains("{*") {
        variants.push(format!("{path}/"));
    }
    variants
}

/// Converts an Axum request into a host. Also returns an error when the path parameters cannot be decoded;
/// the host then has none.
async fn convert(
    request: Request,
    names: &[Arc<str>],
    body_limit: usize,
) -> (ArgumentsHost, Option<BadRequestException>) {
    let (mut parts, body) = request.into_parts();
    let mut params = Vec::with_capacity(names.len());
    let mut rejection = None;
    if !names.is_empty() {
        match RawPathParams::from_request_parts(&mut parts, &()).await {
            Ok(raw) => params.extend(raw.iter().map(|(key, value)| {
                let index = key.strip_prefix('p').and_then(|index| index.parse().ok());
                // Unknown keys come from a router this one is nested in; they keep their name.
                let name = index.and_then(|index: usize| names.get(index)).cloned();
                (name.unwrap_or_else(|| key.into()), value.to_owned())
            })),
            // Axum's message would show the generated parameter name.
            Err(_) => {
                let message = "Failed to decode the path parameters";
                rejection = Some(BadRequestException::new(message));
            }
        }
    }
    // A request without a body, as most `GET` requests are, needs no box for one.
    let body = match body.is_end_stream() {
        true => Body::empty(),
        false => Body::new(body),
    };
    let request = HttpRequest::new(
        parts.method,
        parts.uri,
        parts.headers,
        params,
        body,
        body_limit,
    );
    let request = request.with_extensions(parts.extensions);
    (ArgumentsHost::http(request), rejection)
}

/// Answers a request that matches no route.
async fn answer_not_found(
    not_found: &NotFoundHandler,
    request: Request,
    body_limit: usize,
) -> Response {
    let (host, _) = convert(request, &[], body_limit).await;
    into_axum(not_found.dispatch_http(host).await)
}

/// Converts a pipeline response into an Axum one.
fn into_axum(response: HttpResponse) -> Response {
    response.map(axum::body::Body::new)
}

mod server;

#[cfg(test)]
mod middleware_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod versioned_tests;

//! Compilation of module declarations into routes, once at startup.

use std::{any::TypeId, collections::HashMap, sync::Arc};

use pravel_common::{ContextType, Method};

use crate::{
    AppError, CompiledRoute, HttpRoutes, ModuleBuilder, NotFoundHandler, Pipeline,
    RouteDescription, RouteInfo, VersioningOptions,
    adapter::Candidate,
    controller::BoundController,
    middleware::{Bindings, Pattern},
    path::{join_path, path_params, path_shape},
    pipeline::Enhancers,
    route::{RouteParts, Trigger},
    router_module::module_paths,
    versioning::{clash, describe_version},
};

/// The methods a route for every method (`RouteBuilder::all`) answers.
const ALL_METHODS: [Method; 7] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::DELETE,
    Method::PATCH,
    Method::OPTIONS,
];

/// Returns the method that names a route for every method in a duplicate error (`ALL`).
fn any_method() -> Method {
    Method::from_bytes(b"ALL").unwrap_or(Method::GET)
}

/// Fails with `InvalidHandler` when an argument of the route reads another kind of context than `actual`.
pub(crate) fn check_contexts(
    controller: &BoundController,
    parts: &RouteParts,
    actual: ContextType,
) -> Result<(), AppError> {
    let Some(read) = parts.contexts.iter().find(|read| **read != actual) else {
        return Ok(());
    };
    Err(AppError::InvalidHandler {
        handler: format!("{}::{}", controller.class.name(), parts.handler.name()),
        reason: format!(
            "an argument reads a context of type {read:?}, but the handler runs in one of type {actual:?}"
        ),
    })
}

/// Application settings that shape the routes.
#[derive(Default)]
pub(crate) struct RouteSettings {
    pub(crate) prefix: String,
    /// Routes the prefix does not apply to.
    pub(crate) prefix_exclude: Vec<RouteInfo>,
    pub(crate) versioning: Option<VersioningOptions>,
    pub(crate) body_limit: usize,
}

/// A route found by `compile_routes`, before its methods and middleware are settled.
struct Planned {
    /// `None` for a route that answers every method.
    method: Option<Method>,
    path: String,
    shape: String,
    candidates: Vec<Pending>,
}

/// One handler of a planned route.
struct Pending {
    description: RouteDescription,
    pipeline: Arc<Pipeline>,
    /// Path in NestJS syntax with the module path, without prefix and version: what middleware is matched on.
    declared: String,
    controller: TypeId,
    /// Name of the controller, for error messages.
    class: String,
    /// Whether the handler or its controller declares a version, enabled or not.
    versioned: bool,
}

/// Splits a path into its non-empty segments.
fn segments(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

/// Builds every route's pipeline. `app_*` components of the modules come before `globals`. `distances` holds the
/// length of the longest import path of each module, which orders their middleware.
/// Fails with `InvalidRoute`, also when a handler reads a parameter its path does not define, or `DuplicateRoute`.
pub(crate) fn compile_routes(
    modules: &[ModuleBuilder],
    distances: &[usize],
    globals: &Enhancers,
    settings: &RouteSettings,
) -> Result<HttpRoutes, AppError> {
    let mut levels: Vec<&Enhancers> = modules.iter().map(|module| &module.globals).collect();
    levels.push(globals);
    let globals = Enhancers::merge(&levels);

    let module_paths = module_paths(modules)?;
    let mut bindings = Bindings::new(modules, distances)?;
    let unprefixed = settings
        .prefix_exclude
        .iter()
        .map(|route| Pattern::new(route, true));
    let unprefixed = unprefixed.collect::<Result<Vec<_>, _>>()?;
    let versioning = settings.versioning.as_ref();
    versioning.map(VersioningOptions::check).transpose()?;
    let source = versioning.and_then(VersioningOptions::source);

    // Routes by method (`None` for every method) and path shape. Routes for every method are expanded last, so that a
    // route of one method wins over them wherever it is declared.
    let mut index: HashMap<(Option<Method>, String), usize> = HashMap::new();
    let mut planned: Vec<Planned> = Vec::new();
    for (module, module_path) in modules.iter().zip(&module_paths) {
        for controller in &module.controllers {
            for route in &controller.routes {
                let parts = &route.parts;
                // Routes of other transports are compiled by their own transport.
                let Trigger::Http(http) = &parts.trigger else {
                    continue;
                };
                check_contexts(controller, parts, ContextType::Http)?;
                let declared = join_path(&[module_path, &controller.path, &http.path])?;
                let mut read = parts.path_params.iter();
                if let Some(name) =
                    read.find(|name| !path_params(&declared).any(|known| known == *name))
                {
                    let handler = parts.handler.name();
                    let reason = format!(
                        "handler `{handler}` reads the path parameter `{name}`, which the path does not define"
                    );
                    return Err(AppError::InvalidRoute {
                        path: declared,
                        reason,
                    });
                }
                let on_route = segments(&declared);
                let excluded = unprefixed
                    .iter()
                    .any(|pattern| pattern.matches(http.method.as_ref(), &on_route));
                let prefix = if excluded {
                    ""
                } else {
                    settings.prefix.as_str()
                };
                let version = versioning.and_then(|options| {
                    options.effective(http.version.as_ref(), controller.version.as_ref())
                });
                // Versions in the path give one path per version; the other kinds share one path.
                let in_path = match (&version, versioning) {
                    (Some(version), Some(options)) if source.is_none() => {
                        let uri = |segment: Option<&str>| segment.map(|v| options.uri_segment(v));
                        version.segments().into_iter().map(uri).collect()
                    }
                    _ => vec![None],
                };
                let pipeline = Arc::new(Pipeline::new(
                    &[&globals, &controller.enhancers, &parts.enhancers],
                    route.endpoint.clone(),
                    parts.handler.clone(),
                    controller.class.clone(),
                    http.status,
                ));
                let description = RouteDescription {
                    handler: parts.handler.clone(),
                    class: controller.class.clone(),
                    version: version.clone(),
                    status: http.status,
                    types: parts.types.clone(),
                };
                for segment in in_path {
                    let path = join_path(&[prefix, segment.as_deref().unwrap_or(""), &declared])?;
                    let shape = path_shape(&path);
                    let pending = Pending {
                        description: description.clone(),
                        pipeline: pipeline.clone(),
                        declared: declared.clone(),
                        controller: controller.type_id,
                        class: controller.class.name().to_owned(),
                        versioned: http.version.is_some() || controller.version.is_some(),
                    };
                    let key = (http.method.clone(), shape.clone());
                    let Some(&at) = index.get(&key) else {
                        index.insert(key, planned.len());
                        let method = http.method.clone();
                        planned.push(Planned {
                            method,
                            path,
                            shape,
                            candidates: vec![pending],
                        });
                        continue;
                    };
                    // Handlers of different versions share a path when the version is not in it.
                    let group = planned.get_mut(at).filter(|group| {
                        let clashes =
                            |c: &Pending| clash(c.description.version.as_ref(), version.as_ref());
                        source.is_some() && !group.candidates.iter().any(clashes)
                    });
                    let Some(group) = group else {
                        let method = http.method.clone().unwrap_or_else(any_method);
                        let first = planned.get(at).and_then(|group| {
                            let clashes = |c: &&Pending| {
                                clash(c.description.version.as_ref(), version.as_ref())
                            };
                            group
                                .candidates
                                .iter()
                                .find(clashes)
                                .or(group.candidates.first())
                        });
                        // Without versioning, a declared version is ignored: say so, since it is the likely cause.
                        let detail = match (first, versioning) {
                            (Some(first), Some(_)) => {
                                let old = describe_version(first.description.version.as_ref());
                                let new = describe_version(version.as_ref());
                                let (old_class, new_class) = (&first.class, &pending.class);
                                Some(format!("`{old_class}` ({old}) and `{new_class}` ({new})"))
                            }
                            (Some(first), None) if first.versioned || pending.versioned => {
                                let classes = [&first.class, &pending.class];
                                Some(format!(
                                    "`{}` and `{}`; a version is declared, but versioning is not enabled",
                                    classes[0], classes[1]
                                ))
                            }
                            _ => None,
                        };
                        return Err(AppError::DuplicateRoute {
                            method,
                            path,
                            detail,
                        });
                    };
                    group.candidates.push(pending);
                }
            }
        }
    }

    let not_found = Arc::new(NotFoundHandler {
        filters: globals.filters_to_try(),
    });
    let mut routes = Vec::new();
    for plan in &planned {
        let shape = &plan.shape;
        // An explicit route owns its method, and HEAD when it is GET, unless HEAD has a route of its own.
        let owned = |method: &Method| {
            let key = |method: &Method| index.contains_key(&(Some(method.clone()), shape.clone()));
            key(method) || (*method == Method::HEAD && key(&Method::GET))
        };
        let methods = match &plan.method {
            Some(method) => vec![method.clone()],
            None => ALL_METHODS
                .into_iter()
                .filter(|method| !owned(method))
                .collect(),
        };
        // With a version outside the path, a request is answered among the handlers of the route, then those of GET
        // for a HEAD route, then those of the `all` route of the same path. The choice prefers the exact version, so an
        // earlier handler of another version does not hide a later one.
        let others = |method: Option<Method>| {
            let at = index.get(&(method, shape.clone()));
            let found = at.and_then(|&at| planned.get(at));
            found.into_iter().flat_map(|other| &other.candidates)
        };
        let joined: Vec<&Pending> = match &plan.method {
            Some(method) if source.is_some() => {
                let get = (*method == Method::HEAD).then(|| others(Some(Method::GET)));
                get.into_iter().flatten().chain(others(None)).collect()
            }
            _ => Vec::new(),
        };
        for method in methods {
            // An explicit GET route also serves the HEAD requests that no route of their own takes.
            let own_head = index.contains_key(&(Some(Method::HEAD), shape.clone()));
            let head = method == Method::GET && plan.method.is_some() && !own_head;
            let served = if head {
                vec![Method::GET, Method::HEAD]
            } else {
                vec![method.clone()]
            };
            let mut candidates = Vec::new();
            for pending in plan.candidates.iter().chain(joined.iter().copied()) {
                let on_route = segments(&pending.declared);
                let skip = segments(&plan.path).len().saturating_sub(on_route.len());
                let middleware = bindings.for_route(&on_route, skip, pending.controller, &served);
                let pipeline = match middleware.is_empty() {
                    true => pending.pipeline.clone(),
                    false => Arc::new(pending.pipeline.with_middleware(middleware)),
                };
                candidates.push(Candidate {
                    pipeline,
                    description: pending.description.clone(),
                });
            }
            let first = candidates
                .first()
                .map(|candidate| candidate.pipeline.clone());
            routes.push(CompiledRoute {
                first: first.ok_or(AppError::Internal("a route has no handler"))?,
                method,
                path: plan.path.clone(),
                candidates: candidates.into(),
                source,
                not_found: not_found.clone(),
            });
        }
    }
    bindings.warn_unmatched();
    Ok(HttpRoutes {
        routes,
        not_found,
        body_limit: settings.body_limit,
    })
}

#[cfg(test)]
mod tests {
    use pravel_common::Result;

    use super::*;
    use crate::{Controller, ControllerBuilder, Module, RouteBuilder};

    /// Module and controller without state.
    struct Unit;

    impl Module for Unit {
        type Imports = ();

        /// Creates the module.
        async fn create((): ()) -> Result<Self> {
            Ok(Self)
        }
    }

    impl Unit {
        /// Answers nothing.
        async fn run(self: Arc<Self>) -> Result<()> {
            Ok(())
        }
    }

    impl Controller for Unit {
        type Injectables = [&'static str; 2];

        /// Declares a GET route for the first path, and GET and POST routes for the second.
        fn routes([first, second]: [&'static str; 2]) -> ControllerBuilder<Self> {
            ControllerBuilder::new("a")
                .route(RouteBuilder::get(first).handler(Self::run))
                .route(RouteBuilder::post(second).handler(Self::run))
                .route(RouteBuilder::get(second).handler(Self::run))
        }
    }

    /// Compiles the test controller with the given paths under the prefix `p`.
    fn compile(paths: [&'static str; 2]) -> Result<Vec<String>, AppError> {
        let mut module = ModuleBuilder::new::<Unit>();
        module.controller(&Arc::new(Unit), paths);
        let settings = RouteSettings {
            prefix: "p".to_owned(),
            ..RouteSettings::default()
        };
        let compiled = compile_routes(&[module], &[], &Enhancers::default(), &settings)?;
        let describe = |route: &CompiledRoute| format!("{} {}", route.method(), route.path());
        Ok(compiled.routes.iter().map(describe).collect())
    }

    /// Paths get the prefix, and one path may serve several methods.
    #[test]
    fn full_paths() {
        assert_eq!(
            compile([":id", "/x/"]).unwrap(),
            ["GET /p/a/:id", "POST /p/a/x", "GET /p/a/x"]
        );
    }

    /// The same method and path is a duplicate even when parameter names or slashes differ.
    #[test]
    fn duplicates() {
        for paths in [["x", "/x/"], [":id", ":name"]] {
            let error = compile(paths).unwrap_err();
            assert!(matches!(error, AppError::DuplicateRoute { .. }));
        }
        assert!(matches!(
            compile(["x", ":"]).unwrap_err(),
            AppError::InvalidRoute { .. }
        ));
    }

    /// Handlers are named after their function and controllers after their type.
    #[test]
    fn default_names() {
        let mut module = ModuleBuilder::new::<Unit>();
        module.controller(&Arc::new(Unit), ["x", "y"]);
        let controller = &module.controllers[0];
        assert_eq!(controller.class.name(), "Unit");
        assert_eq!(controller.routes[0].parts.handler.name(), "run");
    }
}

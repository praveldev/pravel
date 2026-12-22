//! Middleware with dependencies: how it is bound to routes, and which routes a binding covers.

use std::{any::TypeId, borrow::Cow, sync::Arc};

use pravel_common::{ArgumentsHost, BoxFuture, HttpResponse, Method, Middleware, Next, Result};

use crate::{AppError, Controller, ModuleBuilder, path::join_path};

/// Middleware behind a trait object.
pub(crate) trait ErasedMiddleware: Send + Sync {
    /// Runs the middleware around `next` through a boxed future.
    fn call<'a>(
        &'a self,
        host: &'a ArgumentsHost,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<HttpResponse>>;
}

impl<M: Middleware> ErasedMiddleware for M {
    /// Boxes the middleware's future, which also holds `next`.
    fn call<'a>(
        &'a self,
        host: &'a ArgumentsHost,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<HttpResponse>> {
        Box::pin(self.handle(host, next))
    }
}

/// A route or a group of routes, for `for_routes`, `exclude` and the global prefix exclusions (`RouteInfo`).
#[derive(Clone, Debug)]
pub struct RouteInfo {
    /// `None` for every method.
    method: Option<Method>,
    path: String,
}

impl RouteInfo {
    /// Matches every method on `path` and on every path below it, like a plain string in `forRoutes('cats')`. In
    /// `exclude` it matches `path` itself only, as in NestJS. Paths use route syntax without the global prefix:
    /// `cats`, `cats/:id`, `cats/*rest`. A bare `*` covers every route, `/` included, in `for_routes` and `exclude`.
    pub fn path(path: &str) -> Self {
        Self {
            method: None,
            path: path.to_owned(),
        }
    }

    /// Matches one method on `path` itself (`{ path, method }`). GET also covers HEAD.
    pub fn new(method: Method, path: &str) -> Self {
        Self {
            method: Some(method),
            path: path.to_owned(),
        }
    }
}

impl From<&str> for RouteInfo {
    /// Same as [`RouteInfo::path`].
    fn from(path: &str) -> Self {
        Self::path(path)
    }
}

/// How a pattern compares with the requests a route serves: with none of them, with some, or with all.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tri {
    No,
    Maybe,
    Yes,
}

/// One segment of a path that a pattern is compared with.
enum Seg<'a> {
    Lit(Cow<'a, str>),
    /// Any one segment, or one that is not known.
    Any,
    /// Every segment that is left (`*rest`).
    Rest,
}

impl<'a> Seg<'a> {
    /// A segment of a route's declared path, which `join_path` percent-encoded: `:id` is any segment, `*rest` the
    /// rest of the path.
    fn declared(part: &&'a str) -> Self {
        match part.chars().next() {
            Some(':') => Self::Any,
            Some('*') => Self::Rest,
            _ => Self::Lit(decode(part).unwrap_or(Cow::Borrowed(part))),
        }
    }

    /// A segment of a request path, percent-decoded as the router decodes it. A segment that cannot be decoded, or
    /// that holds an encoded slash, is not known: in doubt, a binding applies and an exclusion does not.
    fn requested(part: &'a str) -> Self {
        match decode(part) {
            Some(text) if !text.contains('/') => Self::Lit(text),
            _ => Self::Any,
        }
    }
}

/// Decodes `%XX` escapes. Returns `None` for a broken escape or a result that is not UTF-8.
fn decode(part: &str) -> Option<Cow<'_, str>> {
    if !part.contains('%') {
        return Some(Cow::Borrowed(part));
    }
    let mut bytes = Vec::with_capacity(part.len());
    let mut rest = part.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let mut digit = || rest.next().and_then(|digit| char::from(digit).to_digit(16));
        let (high, low) = (digit()?, digit()?);
        bytes.push(u8::try_from(high * 16 + low).ok()?);
    }
    String::from_utf8(bytes).ok().map(Cow::Owned)
}

/// A [`RouteInfo`] with its path checked and split, ready to be compared with paths.
#[derive(Clone)]
pub(crate) struct Pattern {
    method: Option<Method>,
    segments: Vec<String>,
    /// Whether the pattern also covers the paths below its own.
    below: bool,
    /// Whether letters of different case are the same. A binding folds case and an exclusion does not, so that a
    /// request spelled differently is still covered by the binding and never left out by the exclusion.
    fold: bool,
}

impl Pattern {
    /// Checks the path of `info`. With `exact`, which an exclusion is, a path without a method matches itself only
    /// and case matters. Fails with `InvalidRoute` when the path is malformed.
    pub(crate) fn new(info: &RouteInfo, exact: bool) -> Result<Self, AppError> {
        // A bare `*` covers every path, `/` included (`SIMPLE_WILDCARDS` of NestJS).
        let catch_all = ["*", "/*", "/*/", "(.*)", "/(.*)"].contains(&info.path.as_str());
        let path = join_path(&[if catch_all { "/" } else { &info.path }])?;
        // The segments stay as `join_path` wrote them: a literal `%3Aid` must not become the parameter `:id`. A
        // literal is decoded when it is compared.
        Ok(Self {
            method: info.method.clone(),
            segments: path
                .split('/')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect(),
            below: catch_all || (!exact && info.method.is_none()),
            fold: !exact,
        })
    }

    /// Tells whether the pattern covers every request of a route of the declared path `route`, as for the global
    /// prefix. `method` is `None` for a route that answers every method.
    pub(crate) fn matches(&self, method: Option<&Method>, route: &[&str]) -> bool {
        self.eval(method, route.iter().map(Seg::declared)) == Tri::Yes
    }

    /// Compares the pattern with the segments of a path, from the first. `method` is `None` for a route that
    /// answers every method, which only a pattern without a method covers. A parameter or wildcard segment of the
    /// pattern matches any segment, a literal one the same literal. Segments that are not known give `Maybe`.
    fn eval<'a>(&self, method: Option<&Method>, mut route: impl Iterator<Item = Seg<'a>>) -> Tri {
        let covered = match (&self.method, method) {
            (None, _) => true,
            (Some(wanted), Some(actual)) => {
                wanted == actual || (*wanted == Method::GET && *actual == Method::HEAD)
            }
            (Some(_), None) => false,
        };
        if !covered {
            return Tri::No;
        }
        let mut unknown = false;
        for segment in &self.segments {
            let Some(part) = route.next() else {
                return Tri::No;
            };
            if segment.starts_with('*') {
                return if unknown { Tri::Maybe } else { Tri::Yes };
            }
            match part {
                Seg::Rest => return Tri::Maybe,
                Seg::Any => unknown |= !segment.starts_with(':'),
                Seg::Lit(_) if segment.starts_with(':') => {}
                Seg::Lit(text) => {
                    let literal = decode(segment).unwrap_or(Cow::Borrowed(segment));
                    let same = match self.fold {
                        true => text.eq_ignore_ascii_case(&literal),
                        false => *text == *literal,
                    };
                    if !same {
                        return Tri::No;
                    }
                }
            }
        }
        match (route.next(), self.below, unknown) {
            (Some(_), false, _) => Tri::No,
            (_, _, true) => Tri::Maybe,
            _ => Tri::Yes,
        }
    }

    /// Describes the pattern for a log line.
    fn describe(&self) -> String {
        let method = self.method.as_ref().map_or("ALL", Method::as_str);
        format!("{method} /{}", self.segments.join("/"))
    }
}

/// The routes a middleware is bound to.
enum Target {
    Controller(TypeId),
    Routes(RouteInfo),
}

/// One `apply(..).exclude(..).for_routes(..)`, as declared by a module.
#[derive(Default)]
pub(crate) struct Binding {
    middleware: Vec<Arc<dyn ErasedMiddleware>>,
    exclude: Vec<RouteInfo>,
    targets: Vec<Target>,
}

/// Binds middleware to routes (`MiddlewareConsumer`). Obtained from `ModuleBuilder::apply`. The binding is recorded
/// when the value is dropped or consumed by `for_routes`, and only if it names routes.
pub struct MiddlewareBinding<'a> {
    module: &'a mut ModuleBuilder,
    binding: Binding,
}

impl ModuleBuilder {
    /// Starts binding middleware (`consumer.apply(..)`). Nothing is bound until `for_routes` or `for_controller`.
    pub fn apply<W: Middleware>(&mut self, middleware: W) -> MiddlewareBinding<'_> {
        MiddlewareBinding {
            module: self,
            binding: Binding::default(),
        }
        .apply(middleware)
    }
}

impl MiddlewareBinding<'_> {
    /// Adds another middleware, which runs after those already listed (`apply(A, B)`).
    #[must_use = "the middleware runs nowhere until `for_routes` or `for_controller` is called"]
    pub fn apply<W: Middleware>(mut self, middleware: W) -> Self {
        self.binding.middleware.push(Arc::new(middleware));
        self
    }

    /// Leaves out routes (`exclude`). May be called several times.
    #[must_use = "the middleware runs nowhere until `for_routes` or `for_controller` is called"]
    pub fn exclude(mut self, route: impl Into<RouteInfo>) -> Self {
        self.binding.exclude.push(route.into());
        self
    }

    /// Binds to the routes matching any of `routes` (`forRoutes('cats', ..)`).
    pub fn for_routes<I, R>(mut self, routes: I)
    where
        I: IntoIterator<Item = R>,
        R: Into<RouteInfo>,
    {
        let targets = routes.into_iter().map(|route| Target::Routes(route.into()));
        self.binding.targets.extend(targets);
    }

    /// Binds to every route of the controller `C`, wherever it is registered (`forRoutes(CatsController)`).
    pub fn for_controller<C: Controller>(mut self) -> Self {
        self.binding
            .targets
            .push(Target::Controller(TypeId::of::<C>()));
        self
    }
}

impl Drop for MiddlewareBinding<'_> {
    /// Records the binding in the module. One that names no routes is dropped with a warning, because it would
    /// otherwise protect nothing without a sign.
    fn drop(&mut self) {
        match (
            self.binding.targets.is_empty(),
            self.binding.middleware.is_empty(),
        ) {
            (false, _) => self.module.bindings.push(std::mem::take(&mut self.binding)),
            (true, false) => tracing::warn!(
                "middleware of module `{}` is bound to no route and does not run; call `for_routes` or `for_controller`",
                self.module.name()
            ),
            (true, true) => {}
        }
    }
}

/// A middleware of a route, with the check that decides per request whether it runs.
#[derive(Clone)]
pub(crate) struct Slot {
    pub(crate) middleware: Arc<dyn ErasedMiddleware>,
    /// `None` when the binding covers every request the route serves.
    pub(crate) when: Option<Arc<Cond>>,
}

/// What a request must satisfy for a binding to run on a route when that depends on the path of the request.
pub(crate) struct Cond {
    /// Segments of the global prefix and the version in the path, which patterns do not hold.
    skip: usize,
    /// Patterns of which one must cover the request. Empty when the binding covers it anyway.
    targets: Vec<Pattern>,
    /// Exclusions that may cover the request.
    excludes: Vec<Pattern>,
}

impl Cond {
    /// Tells whether the middleware runs for the request of `host`. Allocates only for a segment with `%` in it.
    pub(crate) fn applies(&self, host: &ArgumentsHost) -> bool {
        let Ok(http) = host.switch_to_http() else {
            return true;
        };
        let path = http.get_request().uri().path();
        // A trailing slash is served as the route without it, and has no segment of its own. The router serves no other
        // empty segment: in doubt, the binding applies.
        if path.contains("//") {
            return true;
        }
        let segments = || {
            let parts = path.split('/').filter(|part| !part.is_empty());
            parts.skip(self.skip).map(Seg::requested)
        };
        let method = Some(http.get_request().method());
        let covered = |pattern: &Pattern| pattern.eval(method, segments());
        (self.targets.is_empty() || self.targets.iter().any(|t| covered(t) != Tri::No))
            && !self.excludes.iter().any(|e| covered(e) == Tri::Yes)
    }
}

/// The bindings of every module, checked and in the order their middleware runs.
pub(crate) struct Bindings {
    entries: Vec<Entry>,
}

/// A binding with its patterns compiled.
struct Entry {
    module: &'static str,
    middleware: Vec<Arc<dyn ErasedMiddleware>>,
    exclude: Vec<Pattern>,
    /// Each target with whether it matched a route.
    targets: Vec<(Compiled, bool)>,
}

/// A [`Target`] with its path checked.
enum Compiled {
    Controller(TypeId),
    Routes(Pattern),
}

impl Bindings {
    /// Collects the bindings of `modules`, those of modules nearer the root first (`distances` holds the length of
    /// the longest import path of each), then in pre-order and declaration order. Fails with `InvalidRoute` when a
    /// path is malformed.
    pub(crate) fn new(modules: &[ModuleBuilder], distances: &[usize]) -> Result<Self, AppError> {
        let mut order: Vec<_> = modules.iter().enumerate().collect();
        order.sort_by_key(|(index, _)| distances.get(*index).copied().unwrap_or(0));
        let mut entries = Vec::new();
        for (_, module) in order {
            for binding in &module.bindings {
                let mut targets = Vec::new();
                for target in &binding.targets {
                    targets.push((
                        match target {
                            Target::Controller(id) => Compiled::Controller(*id),
                            Target::Routes(info) => Compiled::Routes(Pattern::new(info, false)?),
                        },
                        false,
                    ));
                }
                let exclude = binding.exclude.iter();
                entries.push(Entry {
                    module: module.name(),
                    middleware: binding.middleware.clone(),
                    exclude: exclude
                        .map(|route| Pattern::new(route, true))
                        .collect::<Result<_, _>>()?,
                    targets,
                });
            }
        }
        Ok(Self { entries })
    }

    /// Returns the middleware of a route, in the order it runs: for each binding in order, once, when one of its
    /// targets covers the route and none of its exclusions does. `route` holds the segments of the route's declared
    /// path, `skip` the segments of the prefix and the version before them, and `methods` those of the requests the
    /// route serves. A binding that covers some of the
    /// requests of the route gets a check that runs per request; one that covers all of them gets none.
    pub(crate) fn for_route(
        &mut self,
        route: &[&str],
        skip: usize,
        controller: TypeId,
        methods: &[Method],
    ) -> Vec<Slot> {
        // The requests of a route may have more than one method: HEAD requests reach a GET route.
        let compare = |pattern: &Pattern| {
            let eval = |method| pattern.eval(Some(method), route.iter().map(Seg::declared));
            let each = methods.iter().map(eval);
            each.reduce(|first, next| if first == next { first } else { Tri::Maybe })
                .unwrap_or(Tri::No)
        };
        let mut found = Vec::new();
        'entries: for entry in &mut self.entries {
            let (mut covered, mut targets) = (Tri::No, Vec::new());
            for (target, used) in &mut entry.targets {
                let hit = match target {
                    Compiled::Controller(id) if *id == controller => Tri::Yes,
                    Compiled::Controller(_) => Tri::No,
                    Compiled::Routes(pattern) => compare(pattern),
                };
                if let (Compiled::Routes(pattern), true) = (&*target, hit != Tri::No) {
                    targets.push(pattern.clone());
                }
                *used |= hit != Tri::No;
                covered = covered.max(hit);
            }
            let mut excludes = Vec::new();
            for pattern in &entry.exclude {
                match compare(pattern) {
                    Tri::Yes if covered != Tri::No => continue 'entries,
                    Tri::Maybe => excludes.push(pattern.clone()),
                    _ => {}
                }
            }
            if covered == Tri::No {
                continue;
            }
            let targets = if covered == Tri::Yes {
                Vec::new()
            } else {
                targets
            };
            let depends = covered == Tri::Maybe || !excludes.is_empty();
            let when = depends.then(|| {
                Arc::new(Cond {
                    skip,
                    targets,
                    excludes,
                })
            });
            for middleware in &entry.middleware {
                let (middleware, when) = (middleware.clone(), when.clone());
                found.push(Slot { middleware, when });
            }
        }
        found
    }

    /// Logs one warning for every path that matched no route.
    pub(crate) fn warn_unmatched(&self) {
        for entry in &self.entries {
            for (target, used) in &entry.targets {
                if let (Compiled::Routes(pattern), false) = (target, used) {
                    let (module, route) = (entry.module, pattern.describe());
                    tracing::warn!(
                        "middleware of module `{module}` is bound to `{route}`, which matches no route"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares a pattern with the declared path `route`, for a route of `GET`.
    fn compare(info: RouteInfo, exact: bool, route: &[&str]) -> Tri {
        let pattern = Pattern::new(&info, exact).unwrap();
        pattern.eval(Some(&Method::GET), route.iter().map(Seg::declared))
    }

    /// The three answers: a literal against a literal, a literal against a parameter, a parameter against a literal.
    #[test]
    fn a_comparison_is_decided_at_init_only_when_it_does_not_depend_on_the_request() {
        let path = RouteInfo::path;
        assert!(compare(path("cats/health"), true, &["cats", "health"]) == Tri::Yes);
        assert!(compare(path("cats/health"), true, &["cats", "other"]) == Tri::No);
        assert!(compare(path("cats/health"), true, &["cats", ":id"]) == Tri::Maybe);
        assert!(compare(path("cats/:id"), true, &["cats", "health"]) == Tri::Yes);
        assert!(compare(path("cats/health"), true, &["cats", "*rest"]) == Tri::Maybe);
        assert!(compare(path("cats/*rest"), true, &["cats", "*rest"]) == Tri::Yes);
        // A path below needs a pattern that covers what is below.
        assert!(compare(path("cats"), true, &["cats", ":id"]) == Tri::No);
        assert!(compare(path("cats"), false, &["cats", ":id"]) == Tri::Yes);
        // A route's declared path is encoded, a pattern is written plain, as for the global prefix.
        assert!(compare(path("café/x"), true, &["caf%C3%A9", "x"]) == Tri::Yes);
        // An escaped `:` or `*` is a literal, not a parameter or a wildcard.
        assert!(compare(path("cats/%3Aid"), true, &["cats", "x"]) == Tri::No);
        assert!(compare(path("cats/%3Aid"), true, &["cats", "%3Aid"]) == Tri::Yes);
        assert!(compare(path("cats/%2Aall"), false, &["cats", "x", "y"]) == Tri::No);
        // A mismatch after an unknown segment still decides.
        assert!(compare(path("cats/health/x"), true, &["cats", ":id", "y"]) == Tri::No);
    }

    /// Escapes are decoded as the router decodes them, and what cannot be decoded is not known.
    #[test]
    fn escapes_are_decoded_per_segment() {
        let text = |part| match Seg::requested(part) {
            Seg::Lit(text) => Some(text.into_owned()),
            _ => None,
        };
        assert_eq!(text("he%61lth").as_deref(), Some("health"));
        assert_eq!(text("%C3%A9").as_deref(), Some("é"));
        assert_eq!(text("a%2Fb"), None);
        assert_eq!(text("%zz"), None);
        assert_eq!(text("%4"), None);
        assert_eq!(text("%FF"), None);
    }
}

//! Middleware, versioning, prefix exclusions and module paths, run through the routes that `init` compiles (groups MW,
//! VR and SM of the design notes).

use std::{
    cell::RefCell,
    marker::PhantomData,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use pravel_common::{
    ArgumentsHost, Body, BoxFuture, CanActivate, ContextType, Exception, ExceptionFilter,
    ExecutionContext, ForbiddenException, HeaderMap, HeaderName, HeaderValue, HttpRequest,
    HttpResponse, Method, Middleware, Next, NotFoundException, Reply, Result, RpcMessage,
    StatusCode, Value,
};
use tokio::{net::TcpListener, sync::Notify};

use crate::{
    App, AppError, CompiledRoute, Controller, ControllerBuilder, Factory, GlobalEnhancers,
    HandlerRegistry, HttpAdapter, HttpRoutes, HttpsOptions, Module, ModuleBuilder, NotFoundHandler,
    RouteBuilder, RouteInfo, RouteTree, RouterModule, Routes, ServeOptions, VERSION_NEUTRAL,
    Version, VersioningOptions,
    compiler::{RouteSettings, compile_routes},
    middleware::Pattern,
    pipeline::Enhancers,
    test_log::Captured,
};

thread_local! {
    /// What happened in the current test. Each test runs on its own thread.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Appends an event to the log of the current test.
fn record(event: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(event.into()));
}

/// Returns the events so far and clears the log.
fn take_log() -> Vec<String> {
    LOG.take()
}

/// Controller whose routes the test chooses.
struct Probe;

impl Probe {
    /// Records that the handler ran.
    async fn run(self: Arc<Self>) -> Result<()> {
        record("handler");
        Ok(())
    }

    /// Records that the handler ran, then fails with a 404.
    async fn fail(self: Arc<Self>) -> Result<()> {
        record("handler");
        Err(NotFoundException::new("nope").into())
    }

    /// Records the handler of the first version.
    async fn one(self: Arc<Self>) -> Result<()> {
        record("one");
        Ok(())
    }

    /// Records the handler of the second version.
    async fn two(self: Arc<Self>) -> Result<()> {
        record("two");
        Ok(())
    }

    /// Records the handler that has no version or every version.
    async fn any(self: Arc<Self>) -> Result<()> {
        record("any");
        Ok(())
    }
}

/// How a test describes the controller `Probe`.
type Build = fn() -> ControllerBuilder<Probe>;

impl Controller for Probe {
    type Injectables = Build;

    /// Lets the test build the controller.
    fn routes(build: Build) -> ControllerBuilder<Self> {
        build()
    }
}

/// Declares a module with the given imports, whose `configure` runs the closure.
macro_rules! module {
    ($name:ident [$($import:ty),*] $configure:expr) => {
        struct $name;

        impl Module for $name {
            type Imports = ($(Arc<$import>,)*);

            /// Creates the module.
            async fn create(_: Self::Imports) -> Result<Self> {
                Ok(Self)
            }

            /// Runs the closure of the test.
            fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                ($configure)(module)
            }
        }
    };
}

/// The routes of `cats`: `GET` and `POST` on `cats`, `cats/:id` and `cats/health`, and `GET cats/a/b`.
fn cats() -> ControllerBuilder<Probe> {
    ControllerBuilder::new("cats")
        .route(RouteBuilder::get("").handler(Probe::run))
        .route(RouteBuilder::post("").handler(Probe::run))
        .route(RouteBuilder::get(":id").handler(Probe::run))
        .route(RouteBuilder::post(":id").handler(Probe::run))
        .route(RouteBuilder::get("health").handler(Probe::run))
        .route(RouteBuilder::post("health").handler(Probe::run))
        .route(RouteBuilder::get("a/b").handler(Probe::run))
}

/// Routes of another controller, to tell what a binding does not cover.
fn others() -> ControllerBuilder<Probe> {
    ControllerBuilder::new("dogs").route(RouteBuilder::get("").handler(Probe::run))
}

/// A controller whose path starts like `cats`.
fn catsx() -> ControllerBuilder<Probe> {
    ControllerBuilder::new("catsx").route(RouteBuilder::get("").handler(Probe::run))
}

/// A controller at `path` with one `GET` route that runs `Probe::run`.
fn versioned(path: &'static str) -> ControllerBuilder<Probe> {
    ControllerBuilder::new(path).route(RouteBuilder::get("").handler(Probe::run))
}

/// Middleware that records its name, then continues.
struct Mark(&'static str);

impl Middleware for Mark {
    /// Records the name and returns the response of the rest of the chain.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        record(format!("mw:{}", self.0));
        Ok(next.run().await)
    }
}

/// Guard that records that it ran, and what the middleware stored on the request.
struct Gate;

/// A value the middleware of a test stores on the request.
#[derive(Clone, Debug, PartialEq)]
struct Tag(u32);

impl CanActivate for Gate {
    /// Records the guard and the tag, if any.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        record(format!("guard tag={:?}", ctx.extension::<Tag>()));
        Ok(true)
    }
}

/// Filter that records its name and the message of what it caught.
struct Seen(&'static str);

impl ExceptionFilter for Seen {
    type Exception = Exception;

    /// Records the name and the message of the exception.
    async fn catch(&self, exception: &Exception, _host: &ArgumentsHost) -> Result<Reply> {
        record(format!("filter {}: {exception}", self.0));
        Ok(Reply::data(self.0))
    }
}

/// What `init` handed to the adapter.
struct Served {
    routes: Vec<CompiledRoute>,
    not_found: Arc<NotFoundHandler>,
}

/// What a request got.
struct Answer {
    status: u16,
    headers: HeaderMap,
    log: Vec<String>,
}

/// Adapter that keeps the routes, so that a test can run them.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Option<Served>>>);

impl HttpAdapter for Capture {
    type Service = ();

    /// Keeps the routes and the handler of unmatched requests.
    fn build(self, routes: HttpRoutes) -> Result<(), AppError> {
        let served = Served {
            routes: routes.routes,
            not_found: routes.not_found,
        };
        *self.0.lock().unwrap() = Some(served);
        Ok(())
    }

    /// Never serves.
    async fn serve(
        _service: (),
        _listener: TcpListener,
        _options: ServeOptions,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<()> {
        shutdown.await;
        Ok(())
    }
}

/// Creates an application on the module `M`, lets `setup` configure it, and initializes it.
async fn init_with<M: Module>(
    setup: impl FnOnce(&mut App<M, Capture>),
) -> Result<Served, AppError> {
    let adapter = Capture::default();
    let shared = adapter.0.clone();
    let mut app = Factory::create_with_adapter::<M, _>(adapter).await?;
    setup(&mut app);
    app.init().await?;
    let served = shared.lock().unwrap().take();
    served.ok_or(AppError::Internal("the adapter was not given routes"))
}

/// Creates and initializes an application on `M` without settings.
async fn init<M: Module>() -> Served {
    init_with::<M>(|_| {}).await.unwrap()
}

/// Creates an application on `M` with the given versioning, and lists its routes.
async fn paths_with<M: Module>(options: VersioningOptions) -> Vec<String> {
    let setup = |app: &mut App<M, Capture>| {
        app.enable_versioning(options);
    };
    init_with::<M>(setup).await.unwrap().paths()
}

impl Served {
    /// Lists the routes as `METHOD path`.
    fn paths(&self) -> Vec<String> {
        self.routes.iter().map(describe).collect()
    }

    /// Sends a request to the route of `method` and `path`, or to the handler of unmatched requests when there is
    /// none. The path is also the target of the request.
    async fn call(&self, method: &str, path: &str, headers: &[(&str, &str)]) -> Answer {
        self.call_with(method, path, path, headers).await
    }

    /// Sends a request for the target `target` to the route of `method` and `path`, which may be a different spelling
    /// of a path that the route serves, such as `/cats/he%61lth` for `/cats/:id`.
    async fn call_with(
        &self,
        method: &str,
        path: &str,
        target: &str,
        headers: &[(&str, &str)],
    ) -> Answer {
        self.call_as(method, method, path, target, headers).await
    }

    /// Sends a request of the method `request` to the route of the method `route` and `path`, as the router sends a
    /// HEAD request to the GET route.
    async fn call_as(
        &self,
        route: &str,
        request: &str,
        path: &str,
        target: &str,
        headers: &[(&str, &str)],
    ) -> Answer {
        take_log();
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes()).unwrap();
            map.insert(name, HeaderValue::from_str(value).unwrap());
        }
        let (route, request) = (route.as_bytes(), request.as_bytes());
        let (route, request) = (
            Method::from_bytes(route).unwrap(),
            Method::from_bytes(request).unwrap(),
        );
        let uri = target.parse().unwrap();
        let request = HttpRequest::new(request, uri, map, Vec::new(), Body::empty(), 1024);
        let host = ArgumentsHost::http(request);
        let route = self
            .routes
            .iter()
            .find(|candidate| *candidate.method() == route && candidate.path() == path);
        let response = match route {
            Some(route) => route.dispatch_http(host).await,
            None => self.not_found.dispatch_http(host).await,
        };
        Answer {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            log: take_log(),
        }
    }

    /// Returns the routes whose answer shows the event `event`.
    async fn reached(&self, event: &str) -> Vec<String> {
        let mut found = Vec::new();
        for route in &self.routes {
            let answer = self.call(route.method().as_str(), route.path(), &[]).await;
            if answer.log.iter().any(|logged| logged == event) {
                found.push(describe(route));
            }
        }
        found
    }

    /// Sends `GET /cats` once for each list of headers, and returns the events of each.
    async fn answers(&self, requests: &[&[(&str, &str)]]) -> Vec<Vec<String>> {
        let mut found = Vec::new();
        for headers in requests {
            found.push(self.call("GET", "/cats", headers).await.log);
        }
        found
    }
}

/// Writes a route as `METHOD path`.
fn describe(route: &CompiledRoute) -> String {
    format!("{} {}", route.method(), route.path())
}

// ---------------------------------------------------------------------------------------------------------------
// Middleware (MW).

/// A logger shared with the middleware, as a provider would be.
#[derive(Default)]
struct Logger(AtomicUsize);

/// Middleware that has a dependency.
struct Logging(Arc<Logger>);

impl Middleware for Logging {
    /// Counts the request in the logger, then continues.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        record("mw:logging");
        Ok(next.run().await)
    }
}

/// MW1-a: middleware with a dependency, bound to a controller, runs before the guard of the route and uses it.
#[tokio::test]
async fn mw1_a_middleware_runs_before_the_guard() {
    static LOGGER: std::sync::OnceLock<Arc<Logger>> = std::sync::OnceLock::new();
    module!(Root [] |module: &mut ModuleBuilder| {
        let logger = LOGGER.get_or_init(Arc::default).clone();
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .use_guards(Gate)
                .route(RouteBuilder::get("").handler(Probe::run))
        });
        module.apply(Logging(logger)).for_controller::<Probe>();
    });
    let served = init::<Root>().await;
    let answer = served.call("GET", "/cats", &[]).await;
    assert_eq!(answer.log, ["mw:logging", "guard tag=None", "handler"]);
    assert_eq!(LOGGER.get().unwrap().0.load(Ordering::SeqCst), 1);
}

/// Stores a tag on the request.
struct Tagging;

impl Middleware for Tagging {
    /// Sets the extension, then continues.
    async fn handle(&self, host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        host.set_extension(Tag(7));
        Ok(next.run().await)
    }
}

/// MW1-b: what middleware stores on the request is seen by the guard.
#[tokio::test]
async fn mw1_b_a_guard_sees_the_extension_of_the_middleware() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .use_guards(Gate)
                .route(RouteBuilder::get("").handler(Probe::run))
        });
        module.apply(Tagging).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.log, ["guard tag=Some(Tag(7))", "handler"]);
}

/// Answers `418` without calling the rest of the chain.
struct Teapot;

impl Middleware for Teapot {
    /// Returns its own response.
    async fn handle(&self, _host: &ArgumentsHost, _next: Next<'_>) -> Result<HttpResponse> {
        record("mw:teapot");
        let mut response = HttpResponse::new(Body::empty());
        *response.status_mut() = StatusCode::IM_A_TEAPOT;
        Ok(response)
    }
}

/// MW1-c, MW-R5: a middleware that does not call `next` answers; guard and handler do not run.
#[tokio::test]
async fn mw1_c_answering_early_skips_the_rest() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .use_guards(Gate)
                .route(RouteBuilder::get("").handler(Probe::run))
        });
        module.apply(Teapot).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.status, 418);
    assert_eq!(answer.log, ["mw:teapot"]);
}

/// Adds a header to whatever the rest of the chain answers.
struct Stamp;

impl Middleware for Stamp {
    /// Runs the chain, then stamps its response.
    async fn handle(&self, _host: &ArgumentsHost, next: Next<'_>) -> Result<HttpResponse> {
        let mut response = next.run().await;
        response
            .headers_mut()
            .insert("x-stamp", HeaderValue::from_static("1"));
        Ok(response)
    }
}

/// MW1-d: middleware sees the response of the chain, an error answer included.
#[tokio::test]
async fn mw1_d_middleware_stamps_a_404_of_the_handler() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats").route(RouteBuilder::get("").handler(Probe::fail))
        });
        module.apply(Stamp).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.status, 404);
    assert_eq!(answer.headers["x-stamp"], "1");
}

/// MW2-a, MW2-d: bindings of modules nearer the root run first, by the longest import path, not by the order in
/// which modules were met or by that of their `configure`.
#[tokio::test]
async fn mw2_a_d_modules_nearer_the_root_come_first() {
    module!(Leaf [] |module: &mut ModuleBuilder| {
        module.apply(Mark("leaf")).for_routes(["cats"]);
    });
    module!(Mid [Leaf] |module: &mut ModuleBuilder| {
        module.apply(Mark("mid")).for_routes(["cats"]);
    });
    module!(Root [Leaf, Mid] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("root")).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.log, ["mw:root", "mw:mid", "mw:leaf", "handler"]);
}

/// MW2-b: the middleware of one `apply(A).apply(B)` runs in that order.
#[tokio::test]
async fn mw2_b_apply_order() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("a")).apply(Mark("b")).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.log, ["mw:a", "mw:b", "handler"]);
}

/// MW2-c: two bindings run a middleware twice; one binding with two patterns that both match runs it once.
#[tokio::test]
async fn mw2_c_a_binding_runs_once_per_route() {
    module!(Twice [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes(["cats"]);
        module.apply(Mark("m")).for_routes([RouteInfo::new(Method::GET, "cats/:id")]);
    });
    let answer = init::<Twice>().await.call("GET", "/cats/:id", &[]).await;
    assert_eq!(answer.log, ["mw:m", "mw:m", "handler"]);

    module!(Once [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module
            .apply(Mark("m"))
            .for_routes([RouteInfo::path("cats"), RouteInfo::new(Method::GET, "cats/:id")]);
    });
    let answer = init::<Once>().await.call("GET", "/cats/:id", &[]).await;
    assert_eq!(answer.log, ["mw:m", "handler"]);
}

/// MW3-a: a plain string covers its path and every path below it, for every method, and nothing else.
#[tokio::test]
async fn mw3_a_a_plain_path_covers_the_paths_below() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.controller(&Arc::new(Probe), others);
        module.controller(&Arc::new(Probe), catsx);
        module.apply(Mark("m")).for_routes(["cats"]);
    });
    let reached = init::<Root>().await.reached("mw:m").await;
    assert_eq!(
        reached,
        [
            "GET /cats",
            "POST /cats",
            "GET /cats/:id",
            "POST /cats/:id",
            "GET /cats/health",
            "POST /cats/health",
            "GET /cats/a/b"
        ]
    );
}

/// MW3-a2: a route with a method covers that method on that pattern, and the HEAD of a GET route, which is the
/// same route.
#[tokio::test]
async fn mw3_a2_a_method_and_a_pattern() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes([RouteInfo::new(Method::GET, "cats/:id")]);
    });
    // A parameter of the binding matches a literal segment of a route too, as the route may serve it.
    assert_eq!(
        init::<Root>().await.reached("mw:m").await,
        ["GET /cats/:id", "GET /cats/health"]
    );
    let pattern = Pattern::new(&RouteInfo::new(Method::GET, "cats/:id"), false).unwrap();
    assert!(pattern.matches(Some(&Method::HEAD), &["cats", "1"]));
    assert!(!pattern.matches(Some(&Method::POST), &["cats", "1"]));
    assert!(!pattern.matches(Some(&Method::GET), &["cats"]));
    assert!(!pattern.matches(Some(&Method::GET), &["cats", "1", "x"]));
}

/// MW-R3, finding 1: a binding for `GET cats/health` is compared with the request, so it also runs for the request
/// that the route `cats/:id` serves under another spelling. Each case is the target, and whether the middleware runs.
#[tokio::test]
async fn mw_r3_a_literal_binding_follows_the_request() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes([RouteInfo::new(Method::GET, "cats/health")]);
    });
    let served = init::<Root>().await;
    let cases = [
        ("/cats/health", true),
        ("/cats/1", false),
        ("/cats/he%61lth", true),
        ("/cats/HEALTH", true),
        ("/cats/a%2Fb", true),
        ("/cats/%zz", true),
        ("/cats/health/", true),
        ("/cats//health", true),
        ("/cats/healthy", false),
    ];
    for (target, runs) in cases {
        let answer = served.call_with("GET", "/cats/:id", target, &[]).await;
        assert_eq!(answer.log.contains(&"mw:m".to_owned()), runs, "{target}");
    }
}

/// MW-R3, finding 1: an exclusion of `GET cats/health` leaves out the request that spells the path as it is, or with
/// a percent escape of a letter, and nothing else: another case, an encoded slash, a broken escape or an empty
/// segment do not leave it out. A trailing slash is the same route and does.
#[tokio::test]
async fn mw_r3_b_an_exclusion_follows_the_request() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module
            .apply(Mark("m"))
            .exclude(RouteInfo::new(Method::GET, "cats/health"))
            .for_routes(["cats"]);
    });
    let served = init::<Root>().await;
    let cases = [
        ("/cats/health", false),
        ("/cats/he%61lth", false),
        ("/cats/1", true),
        ("/cats/HEALTH", true),
        ("/cats/a%2Fb", true),
        ("/cats/%zz", true),
        ("/cats/health/", false),
        ("/cats//health", true),
    ];
    for (target, runs) in cases {
        let answer = served.call_with("GET", "/cats/:id", target, &[]).await;
        assert_eq!(answer.log.contains(&"mw:m".to_owned()), runs, "{target}");
    }
    // The literal route is excluded as a whole, without a check per request.
    let answer = served.call("GET", "/cats/health", &[]).await;
    assert!(!answer.log.contains(&"mw:m".to_owned()));
}

/// MW-R3, finding 2: a wildcard with a method covers that method only.
#[tokio::test]
async fn mw_r3_c_a_wildcard_keeps_its_method() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes([RouteInfo::new(Method::GET, "cats/*rest")]);
    });
    let reached = init::<Root>().await.reached("mw:m").await;
    assert!(reached.contains(&"GET /cats/health".to_owned()));
    assert!(!reached.contains(&"POST /cats/health".to_owned()));
}

/// MW-R3, decoded literals: a literal of a pattern is compared with the decoded request, whether it is written with
/// non-ASCII letters, a space or an escape, and a declared route with such a literal still matches it.
#[tokio::test]
async fn mw_r3_d_literals_are_compared_decoded() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("")
                .route(RouteBuilder::get(":kind/secret").handler(Probe::run))
                .route(RouteBuilder::get("café/:id").handler(Probe::run))
        });
        module.apply(Mark("a")).for_routes(["café/secret"]);
        module.apply(Mark("b")).for_routes(["a b/secret"]);
        module.apply(Mark("c")).for_routes(["a%20b/secret"]);
        module.apply(Mark("d")).for_routes(["café"]);
    });
    let served = init::<Root>().await;
    let cases: [(&str, &str, &[&str]); 4] = [
        ("/:kind/secret", "/caf%C3%A9/secret", &["a", "d"]),
        ("/:kind/secret", "/a%20b/secret", &["b", "c"]),
        ("/:kind/secret", "/other/secret", &[]),
        ("/caf%C3%A9/:id", "/caf%C3%A9/1", &["d"]),
    ];
    for (route, target, expected) in cases {
        let answer = served.call_with("GET", route, target, &[]).await;
        let ran: Vec<_> = answer
            .log
            .iter()
            .filter_map(|e| e.strip_prefix("mw:"))
            .collect();
        assert!(
            expected.iter().all(|name| ran.contains(name)),
            "{target}: {ran:?}"
        );
        assert_eq!(ran.len(), expected.len(), "{target}: {ran:?}");
    }
}

/// MW-R3, `*`: a bare wildcard in `for_routes` or `exclude` covers every route, `/` too, and a named one keeps its
/// meaning.
#[tokio::test]
async fn mw_r3_e_a_bare_star_covers_every_route() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.controller(&Arc::new(Probe), || versioned(""));
        module.apply(Mark("all")).for_routes(["*"]);
        module.apply(Mark("slash")).for_routes(["/*"]);
        module.apply(Mark("but")).exclude("*").for_routes(["cats"]);
    });
    let served = init::<Root>().await;
    let all = served.reached("mw:all").await;
    assert_eq!(all.len(), served.routes.len());
    assert!(all.contains(&"GET /cats/a/b".to_owned()) && all.contains(&"GET /".to_owned()));
    assert_eq!(served.reached("mw:slash").await, all);
    assert!(served.reached("mw:but").await.is_empty());
}

/// MW3-n: a binding for HEAD runs for the HEAD requests that a GET route serves, and not for its GET requests.
#[tokio::test]
async fn mw3_n_a_head_binding_covers_head_requests_of_a_get_route() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("h")).for_routes([RouteInfo::new(Method::HEAD, "cats")]);
        module
            .apply(Mark("g"))
            .exclude(RouteInfo::new(Method::HEAD, "cats/health"))
            .for_routes(["cats"]);
    });
    let served = init::<Root>().await;
    let ran = |answer: Answer, name: &str| answer.log.contains(&format!("mw:{name}"));
    let head = served.call_as("GET", "HEAD", "/cats", "/cats", &[]).await;
    assert!(ran(head, "h"));
    assert!(!ran(served.call("GET", "/cats", &[]).await, "h"));
    // The exclusion of HEAD leaves out the HEAD request only.
    let path = "/cats/health";
    assert!(!ran(
        served.call_as("GET", "HEAD", path, path, &[]).await,
        "g"
    ));
    assert!(ran(served.call("GET", path, &[]).await, "g"));
}

/// MW3-b: an exclusion with a method leaves that method out and keeps the others.
#[tokio::test]
async fn mw3_b_exclude_a_method() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module
            .apply(Mark("m"))
            .exclude(RouteInfo::new(Method::GET, "cats/health"))
            .for_routes(["cats"]);
    });
    let reached = init::<Root>().await.reached("mw:m").await;
    assert!(!reached.contains(&"GET /cats/health".to_owned()));
    assert!(reached.contains(&"POST /cats/health".to_owned()));
    assert_eq!(reached.len(), 6);
}

/// MW3-b2: an exclusion matches its own pattern only, not the paths below it.
#[tokio::test]
async fn mw3_b2_an_exclusion_is_exact() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).exclude("cats").for_routes(["cats"]);
    });
    let reached = init::<Root>().await.reached("mw:m").await;
    assert!(!reached.iter().any(|route| route.ends_with(" /cats")));
    assert!(reached.contains(&"GET /cats/:id".to_owned()));
}

/// MW3-c: a binding is written without the global prefix and covers the prefixed route.
#[tokio::test]
async fn mw3_c_the_global_prefix_is_not_written() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes([RouteInfo::new(Method::GET, "cats")]);
    });
    let served = init_with::<Root>(|app| {
        app.set_global_prefix("api");
    })
    .await
    .unwrap();
    let answer = served.call("GET", "/api/cats", &[]).await;
    assert_eq!(answer.log, ["mw:m", "handler"]);
}

/// MW3-e, MW-R3b: versions do not change what a binding covers.
#[tokio::test]
async fn mw3_e_a_binding_covers_every_version() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .version("1")
                .route(RouteBuilder::get("").handler(Probe::run))
                .route(RouteBuilder::get("").version(VERSION_NEUTRAL).handler(Probe::any))
        });
        module.apply(Mark("m")).for_routes(["cats"]);
    });
    let served = init_with::<Root>(|app| {
        app.enable_versioning(VersioningOptions::uri());
    })
    .await
    .unwrap();
    assert_eq!(served.paths(), ["GET /v1/cats", "GET /cats"]);
    assert_eq!(served.reached("mw:m").await, served.paths());
}

/// MW3-d: a path that matches no route is reported once, and a path that matches one is not.
#[tokio::test]
async fn mw3_d_a_pattern_without_a_route_is_a_warning() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes(["cats", "nowhere"]);
    });
    let (captured, _capturing) = Captured::install();
    init::<Root>().await;
    let warnings: Vec<_> = captured
        .events()
        .into_iter()
        .filter(|(level, _)| *level == tracing::Level::WARN)
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].1.contains("/nowhere"), "{warnings:?}");
}

/// MW3-m: a binding that names no route, because `for_routes` was never called or got an empty list, is dropped
/// with a warning that names the module.
#[tokio::test]
async fn mw3_m_a_binding_without_routes_is_a_warning() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        drop(module.apply(Mark("a")).exclude("cats/health"));
        module.apply(Mark("b")).for_routes(Vec::<&str>::new());
        module.apply(Mark("c")).for_routes(["cats"]);
    });
    let (captured, _capturing) = Captured::install();
    let served = init::<Root>().await;
    let warnings = captured
        .events()
        .into_iter()
        .filter(|(level, _)| *level == tracing::Level::WARN);
    assert_eq!(warnings.count(), 2);
    assert!(served.reached("mw:a").await.is_empty());
    assert!(!served.reached("mw:c").await.is_empty());
}

/// Always fails with a 403.
struct Deny;

impl Middleware for Deny {
    /// Records and fails.
    async fn handle(&self, _host: &ArgumentsHost, _next: Next<'_>) -> Result<HttpResponse> {
        record("mw:deny");
        Err(ForbiddenException::new("denied").into())
    }
}

/// MW4-a: an error of middleware goes to the global filters, not to those of the controller.
#[tokio::test]
async fn mw4_a_errors_reach_the_global_filters_only() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .use_filters(Seen("controller"))
                .route(RouteBuilder::get("").handler(Probe::run))
        });
        module.app_filter(Seen("global"));
        module.apply(Deny).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.status, 403);
    assert_eq!(answer.log.len(), 2, "{:?}", answer.log);
    assert_eq!(answer.log[0], "mw:deny");
    assert!(
        answer.log[1].starts_with("filter global: "),
        "{:?}",
        answer.log
    );
}

/// MW4-b: without a global filter the default one answers.
#[tokio::test]
async fn mw4_b_the_default_filter_answers() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .use_filters(Seen("controller"))
                .route(RouteBuilder::get("").handler(Probe::run))
        });
        module.apply(Deny).for_routes(["cats"]);
    });
    let answer = init::<Root>().await.call("GET", "/cats", &[]).await;
    assert_eq!(answer.status, 403);
    assert_eq!(answer.log, ["mw:deny"]);
}

/// MW5, MW-R6: a request that matches no route does not reach middleware, even for a pattern that would cover it.
#[tokio::test]
async fn mw5_unmatched_requests_skip_middleware() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.app_filter(Seen("global"));
        module.apply(Mark("m")).for_routes(["*rest"]);
    });
    let answer = init::<Root>().await.call("GET", "/nowhere", &[]).await;
    assert_eq!(answer.status, 404);
    assert_eq!(answer.log.len(), 1, "{:?}", answer.log);
    assert!(
        answer.log[0].starts_with("filter global: "),
        "{:?}",
        answer.log
    );
    assert!(
        answer.log[0].ends_with("Cannot GET /nowhere"),
        "{:?}",
        answer.log
    );
}

/// What the transport route of a test listens to.
struct Pattern0;

module!(Empty [] |_: &mut ModuleBuilder| {});

/// MW6, MW-R7: a message handler of a controller that a binding names runs without the middleware, and the HTTP
/// route of the same controller runs with it.
#[tokio::test]
async fn mw6_message_handlers_ignore_bindings() {
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Probe), || {
        ControllerBuilder::new("cats")
            .route(RouteBuilder::get("").handler(Probe::run))
            .route(RouteBuilder::for_transport(ContextType::Rpc, Pattern0).handler(Probe::run))
    });
    module.apply(Mark("m")).for_controller::<Probe>();
    let settings = RouteSettings::default();
    let globals = Enhancers::default();
    let modules = std::slice::from_ref(&module);
    let compiled = compile_routes(modules, &[], &globals, &settings).unwrap();
    take_log();
    let request = HttpRequest::new(
        Method::GET,
        "/cats".parse().unwrap(),
        HeaderMap::new(),
        Vec::new(),
        Body::empty(),
        0,
    );
    compiled.routes[0]
        .dispatch_http(ArgumentsHost::http(request))
        .await;
    assert_eq!(take_log(), ["mw:m", "handler"]);

    let registry = HandlerRegistry {
        modules,
        globals: &globals,
    };
    let handlers = registry
        .compile::<Pattern0>(&GlobalEnhancers::default(), false)
        .unwrap();
    let message = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
    handlers[0].pipeline().dispatch(message).await.unwrap();
    assert_eq!(take_log(), ["handler"]);
}

/// A binding whose path is malformed fails `init` with `InvalidRoute`.
#[tokio::test]
async fn a_malformed_binding_path_fails_init() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats);
        module.apply(Mark("m")).for_routes(["cats/:"]);
    });
    let error = init_with::<Root>(|_| {}).await.err().unwrap();
    assert!(matches!(error, AppError::InvalidRoute { .. }), "{error}");
}

/// The rules of a pattern, one by one.
#[test]
fn patterns_compare_segment_by_segment() {
    let pattern = |info: RouteInfo, exact: bool| Pattern::new(&info, exact).unwrap();
    let plain = pattern(RouteInfo::path("cats/:id"), false);
    assert!(plain.matches(None, &["cats", "1"]));
    assert!(plain.matches(None, &["cats", "1", "x"]));
    assert!(plain.matches(None, &["cats", ":name"]));
    assert!(!plain.matches(None, &["cats"]));
    assert!(!plain.matches(None, &["dogs", "1"]));
    let exact = pattern(RouteInfo::path("cats"), true);
    assert!(exact.matches(None, &["cats"]));
    assert!(!exact.matches(None, &["cats", "1"]));
    let wildcard = pattern(RouteInfo::new(Method::GET, "files/*rest"), false);
    assert!(wildcard.matches(Some(&Method::GET), &["files", "a", "b"]));
    assert!(wildcard.matches(Some(&Method::GET), &["files", "*rest"]));
    assert!(!wildcard.matches(Some(&Method::GET), &["files"]));
    let literal = pattern(RouteInfo::path("cats/health"), false);
    assert!(!literal.matches(None, &["cats", ":id"]));
    // A binding folds case; an exclusion and the prefix do not.
    assert!(pattern(RouteInfo::path("Cats"), false).matches(None, &["cats"]));
    assert!(!pattern(RouteInfo::path("Cats"), true).matches(None, &["cats"]));
    // A wildcard does not cover another method.
    assert!(!wildcard.matches(Some(&Method::POST), &["files", "a"]));
    assert!(wildcard.matches(Some(&Method::HEAD), &["files", "a"]));
    // A method does not cover a route for every method.
    assert!(!pattern(RouteInfo::new(Method::GET, "x"), true).matches(None, &["x"]));
    assert!(pattern(RouteInfo::path("/"), false).matches(None, &["x"]));
}

// ---------------------------------------------------------------------------------------------------------------
// Versioning (VR).

/// VR1, VR-R1: versions are ignored when versioning is not enabled.
#[tokio::test]
async fn vr1_versions_are_ignored_without_enable_versioning() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || versioned("cats").version("1"));
    });
    assert_eq!(init::<Root>().await.paths(), ["GET /cats"]);
}

/// VR2-a: the version of a route wins over that of its controller.
#[tokio::test]
async fn vr2_a_the_route_version_wins() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .version("1")
                .route(RouteBuilder::get("").version("2").handler(Probe::run))
        });
    });
    let found = paths_with::<Root>(VersioningOptions::uri()).await;
    assert_eq!(found, ["GET /v2/cats"]);
}

/// VR2-b, VR2-c: a list gives one path per version, and neutral gives a path without a segment.
#[tokio::test]
async fn vr2_b_c_lists_and_neutral() {
    module!(Listed [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || versioned("cats").version(["1", "2"]));
    });
    assert_eq!(
        paths_with::<Listed>(VersioningOptions::uri()).await,
        ["GET /v1/cats", "GET /v2/cats"]
    );
    module!(Neutral [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || versioned("cats").version(VERSION_NEUTRAL));
    });
    assert_eq!(
        paths_with::<Neutral>(VersioningOptions::uri()).await,
        ["GET /cats"]
    );
    module!(Mixed [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            versioned("cats").version(Version::from(["1"]).with_neutral())
        });
    });
    assert_eq!(
        paths_with::<Mixed>(VersioningOptions::uri()).await,
        ["GET /v1/cats", "GET /cats"]
    );
}

/// VR2-d, VR2-g: the default version covers what declares none, and a controller's own version wins over it.
#[tokio::test]
async fn vr2_d_g_the_default_version() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || versioned("cats"));
        module.controller(&Arc::new(Probe), || versioned("dogs").version("2"));
    });
    let options = VersioningOptions::uri().default_version("1");
    assert_eq!(
        paths_with::<Root>(options).await,
        ["GET /v1/cats", "GET /v2/dogs"]
    );
}

/// VR2-e: the prefix is changed or removed.
#[tokio::test]
async fn vr2_e_the_uri_prefix() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || versioned("cats").version("1"));
    });
    let bare = VersioningOptions::uri().prefix("");
    assert_eq!(paths_with::<Root>(bare).await, ["GET /1/cats"]);
    let long = VersioningOptions::uri().prefix("version-");
    assert_eq!(paths_with::<Root>(long).await, ["GET /version-1/cats"]);
    // The prefix does not apply to the other kinds.
    let header = VersioningOptions::header("x-api-version").prefix("version-");
    assert_eq!(paths_with::<Root>(header).await, ["GET /cats"]);
}

/// The module paths of `RouterModule` used by the tests: `AdminModule` under `admin`, `MetricsModule` under it.
struct AppRoutes;

module!(Util [] |module: &mut ModuleBuilder| {
    module.controller(&Arc::new(Probe), || versioned("util"));
});
module!(AdminModule [Util] |module: &mut ModuleBuilder| {
    module.controller(&Arc::new(Probe), || versioned("cats").version("1"));
});
module!(MetricsModule [] |module: &mut ModuleBuilder| {
    module.controller(&Arc::new(Probe), || versioned("stats"));
});
module!(Home [AdminModule, MetricsModule, RouterModule<AppRoutes>] |module: &mut ModuleBuilder| {
    module.controller(&Arc::new(Probe), || versioned("home"));
});

impl Routes for AppRoutes {
    /// Puts `AdminModule` under `admin` and `MetricsModule` under `admin/metrics`.
    fn routes() -> Vec<RouteTree> {
        let metrics = RouteTree::new::<MetricsModule>("metrics");
        vec![RouteTree::new::<AdminModule>("admin").children([metrics])]
    }
}

/// VR2-f, SM3-a: the path is the global prefix, the version, the module path, then the controller path; a module
/// path applies to the controllers its module declares, not to those of its imports.
#[tokio::test]
async fn vr2_f_sm3_a_module_paths() {
    let served = init_with::<Home>(|app| {
        app.set_global_prefix("api");
        app.enable_versioning(VersioningOptions::uri());
    })
    .await
    .unwrap();
    assert_eq!(
        served.paths(),
        [
            "GET /api/home",
            "GET /api/v1/admin/cats",
            "GET /api/util",
            "GET /api/admin/metrics/stats",
        ]
    );
}

/// Names a module twice in a tree, or names one the application does not have.
struct BadRoutes<const TWICE: bool>;

module!(Absent [] |_: &mut ModuleBuilder| {});

impl<const TWICE: bool> Routes for BadRoutes<TWICE> {
    /// Returns a tree with a module of the application twice, or one that is not in it.
    fn routes() -> Vec<RouteTree> {
        if TWICE {
            let again = RouteTree::new::<Util>("again");
            return vec![RouteTree::new::<Util>("once").children([again])];
        }
        vec![RouteTree::new::<Absent>("x")]
    }
}

/// SM3-b, SM-R7: a module that is not in the application, or named twice, fails `init` and is named.
#[tokio::test]
async fn sm3_b_a_bad_tree_fails_init() {
    module!(Missing [Util, RouterModule<BadRoutes<false>>] |_: &mut ModuleBuilder| {});
    let error = init_with::<Missing>(|_| {}).await.err().unwrap();
    assert!(
        matches!(&error, AppError::InvalidRoute { reason, .. } if reason.contains("`Absent`") && reason.contains("not in the application")),
        "{error}"
    );
    module!(Twice [Util, RouterModule<BadRoutes<true>>] |_: &mut ModuleBuilder| {});
    let error = init_with::<Twice>(|_| {}).await.err().unwrap();
    assert!(
        matches!(&error, AppError::InvalidRoute { reason, .. } if reason.contains("`Util` appears twice")),
        "{error}"
    );
}

/// A module generic over a marker, with one controller.
struct Feature<O>(PhantomData<fn() -> O>);

impl<O: Send + Sync + 'static> Module for Feature<O> {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(PhantomData))
    }

    /// Registers the controller.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&Arc::new(Probe), || versioned("cats"));
    }
}

/// First instance of `Feature`.
struct A;
/// Second instance of `Feature`.
struct B;

/// Gives each instance of `Feature` its own path.
struct InstanceRoutes;

impl Routes for InstanceRoutes {
    /// Puts one instance under `a` and the other under `b`.
    fn routes() -> Vec<RouteTree> {
        vec![
            RouteTree::new::<Feature<A>>("a"),
            RouteTree::new::<Feature<B>>("b"),
        ]
    }
}

module!(Both [Feature<A>, Feature<B>, RouterModule<InstanceRoutes>] |_: &mut ModuleBuilder| {});

/// SM3-c: two instances of a generic module with one controller are served under their own paths.
#[tokio::test]
async fn sm3_c_two_instances_get_two_paths() {
    assert_eq!(init::<Both>().await.paths(), ["GET /a/cats", "GET /b/cats"]);
}

/// The controller of the first version of `cats`.
fn cats_v1() -> ControllerBuilder<Probe> {
    ControllerBuilder::new("cats")
        .version("1")
        .route(RouteBuilder::get("").handler(Probe::one))
}

/// The controller of the second version of `cats`.
fn cats_v2() -> ControllerBuilder<Probe> {
    ControllerBuilder::new("cats")
        .version("2")
        .route(RouteBuilder::get("").handler(Probe::two))
}

/// Initializes `M` with versioning in the header `x-api-version`.
async fn by_header<M: Module>() -> Served {
    let setup = |app: &mut App<M, Capture>| {
        app.enable_versioning(VersioningOptions::header("X-API-Version"));
    };
    init_with::<M>(setup).await.unwrap()
}

/// Initializes `M` with versioning in the header `x-api-version`, and returns what `init` returns.
async fn by_header_result<M: Module>() -> Result<Served, AppError> {
    let setup = |app: &mut App<M, Capture>| {
        app.enable_versioning(VersioningOptions::header("X-API-Version"));
    };
    init_with::<M>(setup).await
}

/// VR3-a: the header chooses the handler; a version nobody has is a 404 through the global filters.
#[tokio::test]
async fn vr3_a_the_header_chooses() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), cats_v2);
        module.app_filter(Seen("global"));
    });
    let served = by_header::<Root>().await;
    assert_eq!(served.paths(), ["GET /cats"]);
    let requests: [&[(&str, &str)]; 4] = [
        &[("x-api-version", "1")],
        &[("x-api-version", "2")],
        &[("x-api-version", "3")],
        &[],
    ];
    let found = served.answers(&requests).await;
    assert_eq!(found[0], ["one"]);
    assert_eq!(found[1], ["two"]);
    for missing in &found[2..] {
        assert_eq!(missing.len(), 1);
        assert!(missing[0].ends_with("Cannot GET /cats"), "{missing:?}");
    }
}

/// VR3-b: a neutral handler answers a request without a version, and one with a version nobody has.
#[tokio::test]
async fn vr3_b_neutral_is_the_fallback() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .version(VERSION_NEUTRAL)
                .route(RouteBuilder::get("").handler(Probe::any))
        });
    });
    let served = by_header::<Root>().await;
    let requests: [&[(&str, &str)]; 3] =
        [&[("x-api-version", "1")], &[], &[("x-api-version", "9")]];
    let found = served.answers(&requests).await;
    assert_eq!(found, [["one"], ["any"], ["any"]]);
}

/// VR3-c: a list with neutral answers a request without a version.
#[tokio::test]
async fn vr3_c_a_list_with_neutral() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .version(Version::from(["1"]).with_neutral())
                .route(RouteBuilder::get("").handler(Probe::one))
        });
        module.controller(&Arc::new(Probe), cats_v2);
    });
    let served = by_header::<Root>().await;
    let requests: [&[(&str, &str)]; 3] =
        [&[], &[("x-api-version", "2")], &[("x-api-version", "1")]];
    let found = served.answers(&requests).await;
    assert_eq!(found, [["one"], ["two"], ["one"]]);
}

/// VR3-h: an `all` route of version 2 next to a `get` route of version 1 on one path answers the other methods, and
/// GET with version 2, which the explicit route does not name.
#[tokio::test]
async fn vr3_h_an_all_route_joins_an_explicit_one() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats").version("2").route(RouteBuilder::all("").handler(Probe::two))
        });
    });
    let served = by_header::<Root>().await;
    let (v1, v2) = (&[("x-api-version", "1")][..], &[("x-api-version", "2")][..]);
    for (method, headers, expected) in [("GET", v1, "one"), ("GET", v2, "two"), ("POST", v2, "two")]
    {
        let found = served.call(method, "/cats", headers).await.log;
        assert_eq!(found, [expected], "{method} {headers:?}");
    }
}

/// VR3-n: an `all` route of versions 1 and 2 next to a `get` route of version 1 still answers GET with version 2, and
/// the explicit route answers version 1.
#[tokio::test]
async fn vr3_n_an_all_route_sharing_a_version_still_joins() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), || {
            let all = RouteBuilder::all("").handler(Probe::two);
            ControllerBuilder::new("cats").version(["1", "2"]).route(all)
        });
    });
    let served = by_header::<Root>().await;
    let (v1, v2) = (&[("x-api-version", "1")][..], &[("x-api-version", "2")][..]);
    for (method, headers, expected) in [("GET", v1, "one"), ("GET", v2, "two"), ("POST", v1, "two")]
    {
        let found = served.call(method, "/cats", headers).await.log;
        assert_eq!(found, [expected], "{method} {headers:?}");
    }
}

/// VR3-o: a `head` route of version 1 next to a `get` route of version 2 answers HEAD with version 2 through the
/// handler of GET, and HEAD with version 1 through its own.
#[tokio::test]
async fn vr3_o_a_head_route_falls_back_to_get_of_another_version() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            let head = RouteBuilder::head("").handler(Probe::any);
            ControllerBuilder::new("cats").version("1").route(head)
        });
        module.controller(&Arc::new(Probe), cats_v2);
    });
    let served = by_header::<Root>().await;
    let (v1, v2) = (&[("x-api-version", "1")][..], &[("x-api-version", "2")][..]);
    let head_v2 = served.call("HEAD", "/cats", v2).await.log;
    assert_eq!(head_v2, ["two"]);
    let head_v1 = served.call("HEAD", "/cats", v1).await.log;
    assert_eq!(head_v1, ["any"]);
    let get_v2 = served.call("GET", "/cats", v2).await.log;
    assert_eq!(get_v2, ["two"]);
}

/// VR3-i: an unversioned handler and `VERSION_NEUTRAL` answer the same requests, and so do lists that name one
/// version or both answer a request without one; such a pair fails `init` with `DuplicateRoute`.
#[tokio::test]
async fn vr3_i_overlapping_handlers_are_duplicates() {
    macro_rules! clash {
        ($first:expr, $second:expr) => {{
            module!(Root [] |module: &mut ModuleBuilder| {
                module.controller(&Arc::new(Probe), || cats_with($first));
                module.controller(&Arc::new(Probe), || cats_with($second));
            });
            let error = by_header_result::<Root>().await.err().unwrap();
            assert!(matches!(error, AppError::DuplicateRoute { .. }), "{error}");
        }};
    }
    clash!(Some(VERSION_NEUTRAL), None);
    clash!(Some(Version::from(["1"])), Some(Version::from(["1", "2"])));
    clash!(Some(Version::from("1")), Some(Version::from(["2", "1"])));
    clash!(
        Some(Version::from("1").with_neutral()),
        Some(Version::from("2").with_neutral())
    );
}

/// VR3-l: the message of a duplicate route names the versions that overlap and the two controllers.
#[tokio::test]
async fn vr3_l_a_duplicate_names_the_versions_and_controllers() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || cats_with(Some(Version::from(["1", "2"]))));
        module.controller(&Arc::new(Probe), || cats_with(Some(Version::from("2"))));
    });
    let error = by_header_result::<Root>().await.err().unwrap();
    let message = error.to_string();
    assert!(
        message.starts_with("route GET /cats is declared twice: by "),
        "{message}"
    );
    assert!(message.contains("(versions 1, 2) and"), "{message}");
    assert!(message.contains("(version 2)"), "{message}");
    assert!(message.contains("`Probe`"), "{message}");
    let AppError::DuplicateRoute { detail, .. } = error else {
        panic!("expected a duplicate route: {message}");
    };
    assert!(detail.is_some());
}

/// VR3-m: a declared version is ignored while versioning is off, and the duplicate says so.
#[tokio::test]
async fn vr3_m_a_duplicate_hints_at_disabled_versioning() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || cats_with(None));
        module.controller(&Arc::new(Probe), || cats_with(Some(Version::from("2"))));
    });
    let error = init_with::<Root>(|_| {}).await.err().unwrap();
    let message = error.to_string();
    assert!(message.contains("versioning is not enabled"), "{message}");
}

/// The route `GET cats` of the controller of version `version`, or of none.
fn cats_with(version: Option<Version>) -> ControllerBuilder<Probe> {
    let cats = ControllerBuilder::new("cats");
    let cats = match version {
        Some(version) => cats.version(version),
        None => cats,
    };
    cats.route(RouteBuilder::get("").handler(Probe::one))
}

/// VR3-j, SM-R3: an `all` route does not take HEAD from an explicit GET route, which has its guards; an explicit HEAD
/// route does.
#[tokio::test]
async fn vr3_j_an_explicit_get_owns_head() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .route(RouteBuilder::get("").handler(Probe::one))
                .route(RouteBuilder::all("").handler(Probe::two))
                .route(RouteBuilder::all("x").handler(Probe::two))
                .route(RouteBuilder::get("x").handler(Probe::one))
                .route(RouteBuilder::head("x").handler(Probe::any))
        });
    });
    let paths = init::<Root>().await.paths();
    assert!(!paths.contains(&"HEAD /cats".to_owned()), "{paths:?}");
    assert!(paths.contains(&"HEAD /cats/x".to_owned()), "{paths:?}");
    assert!(paths.contains(&"POST /cats".to_owned()));
}

/// VR3-d: with media type versioning the version is the parameter of `Accept`, wherever it is in the list.
#[tokio::test]
async fn vr3_d_the_accept_header_carries_the_version() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), cats_v2);
    });
    let served = init_with::<Root>(|app| {
        app.enable_versioning(VersioningOptions::media_type("v"));
    })
    .await
    .unwrap();
    let requests: [&[(&str, &str)]; 3] = [
        &[("accept", "application/json;v=2")],
        &[("accept", "text/html, application/json; q=0.9; v=\"1\"")],
        &[("accept", "application/json")],
    ];
    let found = served.answers(&requests).await;
    assert_eq!(found[0], ["two"]);
    assert_eq!(found[1], ["one"]);
    assert!(found[2].is_empty());
}

/// VR3-k: the NestJS spelling `v=` of the media type key works, and options that can never match fail `init`.
#[tokio::test]
async fn vr3_k_versioning_options_are_checked() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v2);
    });
    let spelled = init_with::<Root>(|app| {
        app.enable_versioning(VersioningOptions::media_type("v="));
    })
    .await
    .unwrap();
    let found = spelled
        .answers(&[&[("accept", "application/json;v=2")]])
        .await;
    assert_eq!(found[0], ["two"]);
    for options in [
        VersioningOptions::header("X API"),
        VersioningOptions::header(""),
        VersioningOptions::media_type("v=="),
        VersioningOptions::media_type("="),
        VersioningOptions::media_type("a b"),
    ] {
        let error = init_with::<Root>(|app| {
            app.enable_versioning(options);
        })
        .await
        .err()
        .unwrap();
        assert!(
            matches!(error, AppError::InvalidVersioning { .. }),
            "{error}"
        );
    }
}

/// VR3-g: an unversioned route answers requests that no versioned route does, and the versioned one the others.
#[tokio::test]
async fn vr3_g_unversioned_routes_answer_every_version() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats").route(RouteBuilder::get("").handler(Probe::any))
        });
        module.controller(&Arc::new(Probe), cats_v2);
    });
    let served = by_header::<Root>().await;
    let requests: [&[(&str, &str)]; 3] =
        [&[("x-api-version", "2")], &[], &[("x-api-version", "7")]];
    let found = served.answers(&requests).await;
    assert_eq!(found, [["two"], ["any"], ["any"]]);
}

/// VR3-f, VR-R6: the guard of a handler runs only when that handler is chosen.
#[tokio::test]
async fn vr3_f_a_guard_belongs_to_its_handler() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), || cats_v2().use_guards(Gate));
    });
    let served = by_header::<Root>().await;
    let requests: [&[(&str, &str)]; 2] = [&[("x-api-version", "1")], &[("x-api-version", "2")]];
    let found = served.answers(&requests).await;
    assert_eq!(found[0], ["one"]);
    assert_eq!(found[1], ["guard tag=None", "two"]);
}

/// VR-R3: two handlers of the same version on one path are a duplicate, in the path or in the header.
#[tokio::test]
async fn vr_r3_the_same_version_twice_is_a_duplicate() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), cats_v1);
        module.controller(&Arc::new(Probe), cats_v1);
    });
    for options in [VersioningOptions::uri(), VersioningOptions::header("x")] {
        let error = init_with::<Root>(|app| {
            app.enable_versioning(options);
        })
        .await
        .err()
        .unwrap();
        assert!(matches!(error, AppError::DuplicateRoute { .. }), "{error}");
    }
}

/// VR5, VR-R7: a message handler in a versioned controller is compiled as before, and is no HTTP route.
#[tokio::test]
async fn vr5_message_handlers_are_not_versioned() {
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Probe), || {
        ControllerBuilder::new("cats")
            .version("1")
            .route(RouteBuilder::for_transport(ContextType::Rpc, Pattern0).handler(Probe::run))
    });
    let globals = Enhancers::default();
    let modules = std::slice::from_ref(&module);
    let registry = HandlerRegistry {
        modules,
        globals: &globals,
    };
    let compiled = registry.compile::<Pattern0>(&GlobalEnhancers::default(), false);
    assert_eq!(compiled.unwrap().len(), 1);
    let settings = RouteSettings {
        versioning: Some(VersioningOptions::uri()),
        ..RouteSettings::default()
    };
    let routes = compile_routes(modules, &[], &globals, &settings);
    assert!(routes.unwrap().routes.is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// Small items (SM).

module!(Shop [] |module: &mut ModuleBuilder| {
    module.controller(&Arc::new(Probe), || {
        ControllerBuilder::new("cats")
            .version("1")
            .route(RouteBuilder::get("").handler(Probe::run))
            .route(RouteBuilder::post("").handler(Probe::run))
    });
    module.controller(&Arc::new(Probe), || versioned("health").version("1"));
});

/// SM2-a: routes that match an exclusion keep their path; an exclusion with a method covers that method only, and
/// a route for every method is excluded by an exclusion without a method only.
#[tokio::test]
async fn sm2_a_the_prefix_has_exclusions() {
    module!(Root [] |module: &mut ModuleBuilder| {
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("cats")
                .route(RouteBuilder::get("").handler(Probe::run))
                .route(RouteBuilder::post("").handler(Probe::run))
        });
        module.controller(&Arc::new(Probe), || versioned("health"));
        module.controller(&Arc::new(Probe), || {
            ControllerBuilder::new("any").route(RouteBuilder::all("").handler(Probe::run))
        });
    });
    let exclude = [
        RouteInfo::path("health"),
        RouteInfo::new(Method::GET, "cats"),
        RouteInfo::new(Method::GET, "any"),
    ];
    let served = init_with::<Root>(|app| {
        app.set_global_prefix_excluding("api", exclude);
    })
    .await
    .unwrap();
    let paths = served.paths();
    assert_eq!(&paths[..3], ["GET /cats", "POST /api/cats", "GET /health"]);
    assert_eq!(paths.len(), 10);
    assert!(
        paths[3..].iter().all(|path| path.ends_with(" /api/any")),
        "{paths:?}"
    );
}

/// SM2-b: an excluded route keeps its version segment.
#[tokio::test]
async fn sm2_b_an_excluded_route_keeps_its_version() {
    let served = init_with::<Shop>(|app| {
        app.set_global_prefix_excluding("api", ["health"]);
        app.enable_versioning(VersioningOptions::uri());
    })
    .await
    .unwrap();
    assert_eq!(
        served.paths(),
        ["GET /api/v1/cats", "POST /api/v1/cats", "GET /v1/health"]
    );
}

/// SM-R5: `set_global_prefix` is the prefix without exclusions, and replaces earlier ones.
#[tokio::test]
async fn sm_r5_set_global_prefix_has_no_exclusions() {
    let served = init_with::<Shop>(|app| {
        app.set_global_prefix_excluding("api", ["health"]);
        app.set_global_prefix("v");
    })
    .await
    .unwrap();
    assert_eq!(
        served.paths(),
        ["GET /v/cats", "POST /v/cats", "GET /v/health"]
    );
}

/// What `TlsProbe::serve` saw: whether HTTPS options arrived, and whether their certificate was the expected one.
type SeenOptions = Arc<Mutex<Vec<Option<bool>>>>;

/// An adapter that records the HTTPS options `serve` got, then lets the test stop the application.
struct TlsProbe {
    stopped: Arc<Notify>,
    seen: SeenOptions,
}

impl HttpAdapter for TlsProbe {
    type Service = (Arc<Notify>, SeenOptions);

    /// Hands the notifier and the record to `serve`.
    fn build(self, _routes: HttpRoutes) -> Result<Self::Service, AppError> {
        Ok((self.stopped, self.seen))
    }

    /// Accepts HTTPS, as an adapter with TLS does.
    fn check_serve_options(_options: &ServeOptions) -> std::io::Result<()> {
        Ok(())
    }

    /// Records the options, signals the test, and waits for the stop it asks for.
    async fn serve(
        service: Self::Service,
        _listener: TcpListener,
        options: ServeOptions,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<()> {
        let (stopped, seen) = service;
        let cert_is_known = options.https.map(|https| https.cert_pem() == b"cert");
        seen.lock().unwrap().push(cert_is_known);
        stopped.notify_one();
        shutdown.await;
        Ok(())
    }
}

/// SM-R9 (core part): HTTPS options reach the adapter in `ServeOptions`, plain HTTP leaves them out, and the private
/// key stays out of `Debug`.
#[tokio::test]
async fn sm_https_options_reach_the_adapter() {
    let any_port = SocketAddr::from(([127, 0, 0, 1], 0));
    for (secured, init_first) in [(true, false), (true, true), (false, false)] {
        let seen = SeenOptions::default();
        let stopped = Arc::new(Notify::new());
        let adapter = TlsProbe {
            stopped: stopped.clone(),
            seen: seen.clone(),
        };
        let mut app = Factory::create_with_adapter::<Empty, _>(adapter)
            .await
            .unwrap();
        if init_first {
            app.init().await.unwrap();
        }
        if secured {
            app.set_https_options(HttpsOptions::from_pem("cert", "secret-key"));
        }
        let handle = app.shutdown_handle();
        tokio::spawn(async move {
            stopped.notified().await;
            handle.shutdown();
        });
        app.listen(any_port).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), [secured.then_some(true)]);
    }
    let options = ServeOptions {
        https: Some(HttpsOptions::from_pem("cert", "secret-key")),
        ..ServeOptions::default()
    };
    assert!(!format!("{options:?}").contains("secret"));
}

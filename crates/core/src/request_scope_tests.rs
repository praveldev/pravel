//! Request scope in its macro-free form (group RS of the design notes).
//!
//! Every counter lives in the `Counters` of one test and every event in the thread-local log of its thread, so tests
//! share nothing and may run in parallel.

use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use pravel_common::{
    ArgumentsHost, BadRequestException, Body, BoxFuture, CallHandler, CanActivate, ContextType,
    Exception, ExecutionContext, HeaderMap, HeaderName, HeaderValue, HttpRequest, Interceptor,
    Method, Reply, Result, RpcMessage, Value,
};

use crate::{
    __private::InjectableCache,
    CompiledRoute, Controller, ControllerBuilder, Export, GlobalEnhancers, HandlerRegistry, Import,
    Injectable, Module, ModuleBuilder, RequestProvider, RequestScoped, RequestScopedArg, Resolve,
    RouteBuilder,
    compiler::{RouteSettings, compile_routes},
    context,
    pipeline::Enhancers,
    request_scoped,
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

/// What the instances of one test report.
#[derive(Default)]
struct Counters {
    /// Calls of `create`.
    attempts: AtomicUsize,
    /// Instances dropped.
    dropped: AtomicUsize,
    /// Whether the first call of `Session::create` fails.
    fail_first: bool,
}

/// An instance that reads the tenant from the header `x-tenant`.
struct Tenant {
    name: String,
    counters: Arc<Counters>,
}

impl RequestScoped for Tenant {
    type Dependencies = (Arc<Counters>,);

    /// Reads the header, giving the other tasks a chance to run before the instance exists. Fails with 400 without it.
    async fn create((counters,): Self::Dependencies, ctx: &ExecutionContext) -> Result<Self> {
        counters.attempts.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        let request = ctx.switch_to_http()?.get_request();
        let Some(name) = request.headers().get("x-tenant") else {
            return Err(BadRequestException::new("no tenant").into());
        };
        let name = name.to_str().unwrap_or_default().to_owned();
        Ok(Self { name, counters })
    }
}

impl Drop for Tenant {
    /// Counts the drop.
    fn drop(&mut self) {
        self.counters.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

/// An instance that does not read the context, so that it also works for messages.
struct Session {
    id: usize,
    counters: Arc<Counters>,
}

impl RequestScoped for Session {
    type Dependencies = (Arc<Counters>,);

    /// Numbers the instance. The first call fails when the test says so.
    async fn create((counters,): Self::Dependencies, _ctx: &ExecutionContext) -> Result<Self> {
        let id = counters.attempts.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        if counters.fail_first && id == 0 {
            return Err(BadRequestException::new("first call fails").into());
        }
        Ok(Self { id, counters })
    }
}

impl Drop for Session {
    /// Counts the drop.
    fn drop(&mut self) {
        self.counters.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

/// A request-scoped class that depends on another one.
struct Repo {
    tenant: Arc<Tenant>,
}

impl RequestScoped for Repo {
    type Dependencies = (Arc<RequestProvider<Tenant>>,);

    /// Takes the tenant of the request from its provider.
    async fn create((tenants,): Self::Dependencies, ctx: &ExecutionContext) -> Result<Self> {
        Ok(Self {
            tenant: tenants.get(ctx).await?,
        })
    }
}

/// The singleton factories of a test, and what they report.
#[derive(Clone)]
struct World {
    counters: Arc<Counters>,
    tenants: Arc<RequestProvider<Tenant>>,
    repos: Arc<RequestProvider<Repo>>,
    sessions: Arc<RequestProvider<Session>>,
}

/// Creates the factories of a test.
async fn world(fail_first: bool) -> World {
    let counters = Arc::new(Counters {
        fail_first,
        ..Counters::default()
    });
    let tenants = Arc::new(
        RequestProvider::<Tenant>::inject((counters.clone(),))
            .await
            .unwrap(),
    );
    let repos = RequestProvider::<Repo>::inject((tenants.clone(),)).await;
    let sessions = RequestProvider::<Session>::inject((counters.clone(),)).await;
    World {
        counters,
        tenants,
        repos: Arc::new(repos.unwrap()),
        sessions: Arc::new(sessions.unwrap()),
    }
}

/// Describes the routes of `Shop` for one test.
type Build = fn(&World) -> ControllerBuilder<Shop>;

/// Controller whose routes the test chooses.
struct Shop;

impl Shop {
    /// Records the tenant of the request and the address of its instance.
    async fn tenant(self: Arc<Self>, db: Arc<Tenant>) -> Result<()> {
        record(format!("handler {} {:p}", db.name, Arc::as_ptr(&db)));
        Ok(())
    }

    /// Records the addresses of the tenant, and of the one the repository holds.
    async fn both(self: Arc<Self>, db: Arc<Tenant>, repo: Arc<Repo>) -> Result<()> {
        record(format!(
            "handler {:p} {:p}",
            Arc::as_ptr(&db),
            Arc::as_ptr(&repo.tenant)
        ));
        Ok(())
    }

    /// Records the number of the session.
    async fn session(self: Arc<Self>, session: Arc<Session>) -> Result<()> {
        record(format!("handler session {}", session.id));
        Ok(())
    }

    /// Asks for nothing.
    async fn plain(self: Arc<Self>) -> Result<()> {
        record("handler plain");
        Ok(())
    }
}

impl Controller for Shop {
    type Injectables = (World, Build);

    /// Lets the test build the controller.
    fn routes((world, build): Self::Injectables) -> ControllerBuilder<Self> {
        build(&world)
    }
}

/// Guard that asks for the tenant of the request, and records its address.
struct Peek(Arc<RequestProvider<Tenant>>);

impl CanActivate for Peek {
    /// Records the address of the instance, or fails with the error of its creation.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let db = self.0.get(ctx).await?;
        record(format!("guard {:p}", Arc::as_ptr(&db)));
        Ok(true)
    }
}

/// Guard that asks for the session twice, and records what each call gave.
struct Twice(Arc<RequestProvider<Session>>);

impl CanActivate for Twice {
    /// Records the outcome of two calls in a row.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        for _ in 0..2 {
            match self.0.get(ctx).await {
                Ok(session) => record(format!("guard session {}", session.id)),
                Err(_) => record("guard failed"),
            }
        }
        Ok(true)
    }
}

/// Interceptor that records what the rest of the pipeline did.
struct Around;

impl Interceptor for Around {
    /// Records before and after, and returns the result of the rest.
    async fn intercept(&self, _ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        record("before");
        let result = next.handle().await;
        record(format!("after ok={}", result.is_ok()));
        result
    }
}

/// Module without anything, as the owner of the controller.
struct Empty;

impl Module for Empty {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }
}

/// Compiles `Shop` with the routes of `build` into a module, and returns its routes.
fn compile(world: &World, build: Build) -> Vec<CompiledRoute> {
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Shop), (world.clone(), build));
    let globals = Enhancers::default();
    let settings = RouteSettings::default();
    let compiled = compile_routes(std::slice::from_ref(&module), &[], &globals, &settings);
    compiled.unwrap().routes
}

/// Sends `GET /` with the given headers to a route. Returns the status and the events.
async fn send(
    route: &CompiledRoute,
    headers: &[(&'static str, &'static str)],
) -> (u16, Vec<String>) {
    take_log();
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    let uri = route.path().parse().unwrap();
    let request = HttpRequest::new(Method::GET, uri, map, Vec::new(), Body::empty(), 0);
    let response = route.dispatch_http(ArgumentsHost::http(request)).await;
    (response.status().as_u16(), take_log())
}

/// The route `GET /tenant`, whose handler takes the tenant of the request.
fn tenant_route(world: &World) -> ControllerBuilder<Shop> {
    let source = request_scoped(world.tenants.clone());
    ControllerBuilder::new("tenant").route(
        RouteBuilder::get("")
            .params((source,))
            .handler(Shop::tenant),
    )
}

/// RS1-a, RS7: each request gets its own instance, with the tenant of its header, and the handler reads it as an
/// argument.
#[tokio::test]
async fn rs1_a_one_instance_per_request() {
    let world = world(false).await;
    let routes = compile(&world, tenant_route);
    let (first, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(first, 200);
    assert!(log[0].starts_with("handler acme "), "{log:?}");
    let (_, log) = send(&routes[0], &[("x-tenant", "globex")]).await;
    assert!(log[0].starts_with("handler globex "), "{log:?}");
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 2);
}

/// RS1-b: a guard and the handler of one request get the same instance, and it is created once.
#[tokio::test]
async fn rs1_b_a_guard_and_the_handler_share_the_instance() {
    let world = world(false).await;
    let routes = compile(&world, |world| {
        let source = request_scoped(world.tenants.clone());
        ControllerBuilder::new("tenant").route(
            RouteBuilder::get("")
                .params((source,))
                .use_guards(Peek(world.tenants.clone()))
                .handler(Shop::tenant),
        )
    });
    let (_, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(log.len(), 2, "{log:?}");
    let address = |event: &str| event.rsplit(' ').next().map(str::to_owned);
    assert_eq!(address(&log[0]), address(&log[1]));
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 1);
}

/// RS1-c: a route that does not ask never creates the instance.
#[tokio::test]
async fn rs1_c_a_route_that_does_not_ask_pays_nothing() {
    let world = world(false).await;
    let routes = compile(&world, |_| {
        ControllerBuilder::new("plain").route(RouteBuilder::get("").handler(Shop::plain))
    });
    let (status, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!((status, log), (200, vec!["handler plain".to_owned()]));
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 0);
}

/// RS2: the instance is dropped when the request ends.
#[tokio::test]
async fn rs2_the_instance_is_dropped_with_the_request() {
    let world = world(false).await;
    let routes = compile(&world, tenant_route);
    send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(world.counters.dropped.load(Ordering::SeqCst), 1);
    send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(world.counters.dropped.load(Ordering::SeqCst), 2);
}

/// RS3-a: an error in the creation inside a guard goes to the filters of the route, and the handler does not run.
#[tokio::test]
async fn rs3_a_a_failing_guard_creation_stops_the_request() {
    let world = world(false).await;
    let routes = compile(&world, |world| {
        let source = request_scoped(world.tenants.clone());
        ControllerBuilder::new("tenant").route(
            RouteBuilder::get("")
                .params((source,))
                .use_guards(Peek(world.tenants.clone()))
                .handler(Shop::tenant),
        )
    });
    let (status, log) = send(&routes[0], &[]).await;
    assert_eq!(status, 400);
    assert!(log.is_empty(), "{log:?}");
}

/// RS3-b: an error in the creation inside an argument happens after the "before" part of the interceptors, and goes
/// back through them.
#[tokio::test]
async fn rs3_b_a_failing_argument_passes_back_through_interceptors() {
    let world = world(false).await;
    let routes = compile(&world, |world| {
        let source = request_scoped(world.tenants.clone());
        ControllerBuilder::new("tenant").route(
            RouteBuilder::get("")
                .params((source,))
                .use_interceptors(Around)
                .handler(Shop::tenant),
        )
    });
    let (status, log) = send(&routes[0], &[]).await;
    assert_eq!(status, 400);
    assert_eq!(log, ["before", "after ok=false"]);
}

/// RS3-c: a failed creation is not cached, so the next caller of the same request tries again.
#[tokio::test]
async fn rs3_c_a_failed_creation_is_tried_again() {
    let world = world(true).await;
    let routes = compile(&world, |world| {
        ControllerBuilder::new("plain").route(
            RouteBuilder::get("")
                .use_guards(Twice(world.sessions.clone()))
                .handler(Shop::plain),
        )
    });
    let (_, log) = send(&routes[0], &[]).await;
    assert_eq!(log, ["guard failed", "guard session 1", "handler plain"]);
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 2);
}

/// Guard that asks for the tenant at once from two places in the same request, and from two tasks.
struct Together(Arc<RequestProvider<Tenant>>);

impl CanActivate for Together {
    /// Records whether every caller got the same instance.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let (first, second) = tokio::join!(self.0.get(ctx), self.0.get(ctx));
        let (provider, context) = (self.0.clone(), ctx.clone());
        let spawned = tokio::spawn(async move { provider.get(&context).await });
        let (provider, context) = (self.0.clone(), ctx.clone());
        let other = tokio::spawn(async move { provider.get(&context).await });
        let (third, fourth) = (spawned.await.unwrap()?, other.await.unwrap()?);
        let (first, second) = (first?, second?);
        let same = [&second, &third, &fourth]
            .iter()
            .all(|instance| Arc::ptr_eq(&first, instance));
        record(format!("same {same}"));
        Ok(true)
    }
}

/// RS4: callers that ask at the same time, also from spawned tasks, create the instance once.
#[tokio::test]
async fn rs4_concurrent_callers_create_it_once() {
    let world = world(false).await;
    let routes = compile(&world, |world| {
        ControllerBuilder::new("plain").route(
            RouteBuilder::get("")
                .use_guards(Together(world.tenants.clone()))
                .handler(Shop::plain),
        )
    });
    let (_, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(log, ["same true", "handler plain"]);
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 1);
}

/// RS5: a request-scoped class that depends on another gets the same instance as the handler.
#[tokio::test]
async fn rs5_a_request_scoped_class_depends_on_another() {
    let world = world(false).await;
    let routes = compile(&world, |world| {
        let sources = (
            request_scoped(world.tenants.clone()),
            request_scoped(world.repos.clone()),
        );
        ControllerBuilder::new("both")
            .route(RouteBuilder::get("").params(sources).handler(Shop::both))
    });
    let (_, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    let addresses: Vec<_> = log[0].split(' ').skip(1).collect();
    assert_eq!(addresses[0], addresses[1]);
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 1);
}

/// What the message route of a test listens to.
struct Subject;

/// RS6: a message handler gets one instance per message.
#[tokio::test]
async fn rs6_one_instance_per_message() {
    let world = world(false).await;
    let mut module = ModuleBuilder::new::<Empty>();
    let build: Build = |world| {
        let source = request_scoped(world.sessions.clone());
        let route = RouteBuilder::for_transport(ContextType::Rpc, Subject);
        ControllerBuilder::new("sessions").route(route.params((source,)).handler(Shop::session))
    };
    module.controller(&Arc::new(Shop), (world.clone(), build));
    let globals = Enhancers::default();
    let registry = HandlerRegistry {
        modules: std::slice::from_ref(&module),
        globals: &globals,
    };
    let handlers = registry
        .compile::<Subject>(&GlobalEnhancers::default(), false)
        .unwrap();
    for expected in 0..2 {
        take_log();
        let host = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
        handlers[0].pipeline().dispatch(host).await.unwrap();
        assert_eq!(take_log(), [format!("handler session {expected}")]);
    }
    assert_eq!(world.counters.dropped.load(Ordering::SeqCst), 2);
}

/// Exports only the provider of the tenants, as a module that hides everything else would.
struct TenantsModule {
    provider: Arc<RequestProvider<Tenant>>,
}

impl Module for TenantsModule {
    type Imports = ();

    /// Never called: the test builds the module by hand.
    async fn create((): ()) -> Result<Self> {
        Err(BadRequestException::new("built by hand").into())
    }
}

impl Export<RequestProvider<Tenant>> for TenantsModule {
    /// Returns the provider.
    fn export(&self) -> Arc<RequestProvider<Tenant>> {
        self.provider.clone()
    }
}

/// What the module of the controller sees: one import, which exports only `RequestProvider<Tenant>`.
struct ImportScope {
    tenants: TenantsModule,
}

impl<T> Resolve<T, Import<0>> for ImportScope
where
    T: ?Sized + Send + Sync + 'static,
    TenantsModule: Export<T>,
{
    const DEPTH: usize = 0;

    /// Returns what the imported module exports.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>> {
        Box::pin(std::future::ready(Ok(self.tenants.export())))
    }
}

/// A guard that the module creates, which asks for the tenant.
struct ImportedPeek(Arc<RequestProvider<Tenant>>);

impl Injectable for ImportedPeek {
    type Dependencies = (Arc<RequestProvider<Tenant>>,);

    /// Keeps the provider.
    async fn inject((provider,): Self::Dependencies) -> Result<Self> {
        Ok(Self(provider))
    }
}

impl CanActivate for ImportedPeek {
    /// Records the address of the instance of the request.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let db = self.0.get(ctx).await?;
        record(format!("guard {:p}", Arc::as_ptr(&db)));
        Ok(true)
    }
}

/// A service that the module creates, which is given the context of the request and asks for the tenant.
struct Audit(Arc<RequestProvider<Tenant>>);

impl Injectable for Audit {
    type Dependencies = (Arc<RequestProvider<Tenant>>,);

    /// Keeps the provider.
    async fn inject((provider,): Self::Dependencies) -> Result<Self> {
        Ok(Self(provider))
    }
}

impl Audit {
    /// Records the address of the instance of the request.
    async fn log(&self, ctx: &ExecutionContext) -> Result<()> {
        let db = self.0.get(ctx).await?;
        record(format!("service {:p}", Arc::as_ptr(&db)));
        Ok(())
    }
}

/// Controller whose argument, guard and service the module creates.
struct Wired;

impl Controller for Wired {
    type Injectables = (Arc<RequestScopedArg<Tenant>>, Arc<ImportedPeek>, Arc<Audit>);

    /// One route: the guard, then a handler that gets the argument and calls the service.
    fn routes((arg, guard, audit): Self::Injectables) -> ControllerBuilder<Self> {
        let handler = move |_: Arc<Self>, db: Arc<Tenant>, ctx: ExecutionContext| {
            let audit = audit.clone();
            async move {
                record(format!("handler {:p}", Arc::as_ptr(&db)));
                audit.log(&ctx).await
            }
        };
        ControllerBuilder::new("wired").route(
            RouteBuilder::get("")
                .params((arg, context()))
                .use_guards(guard)
                .handler(handler),
        )
    }
}

/// RS-X6 (twin) and RS-R: a module that imports a module exporting only `RequestProvider<Tenant>` resolves the
/// argument, a guard and a service from it, and all three share the one instance of the request.
#[tokio::test]
async fn rs_x6_the_provider_of_an_import_serves_argument_guard_and_service() {
    let world = world(false).await;
    let scope = ImportScope {
        tenants: TenantsModule {
            provider: world.tenants.clone(),
        },
    };
    let injectables = InjectableCache::default().create(&scope).await.unwrap();
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Wired), injectables);
    let globals = Enhancers::default();
    let settings = RouteSettings::default();
    let compiled = compile_routes(std::slice::from_ref(&module), &[], &globals, &settings);
    let routes = compiled.unwrap().routes;
    let (status, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(status, 200);
    let addresses: Vec<_> = log
        .iter()
        .filter_map(|event| event.rsplit(' ').next())
        .collect();
    assert_eq!(log.len(), 3, "{log:?}");
    assert!(addresses.iter().all(|address| *address == addresses[0]));
    assert_eq!(world.counters.attempts.load(Ordering::SeqCst), 1);
}

// ---------------------------------------------------------------------------------------------------------------
// Release at the end of the pipeline (RS-R2) and one slot per provider (RS-R1).

/// A request-scoped class that keeps the context of its request, as `@Inject(REQUEST)` does in NestJS.
struct Holder {
    _ctx: ExecutionContext,
    counters: Arc<Counters>,
}

impl RequestScoped for Holder {
    type Dependencies = (Arc<Counters>,);

    /// Keeps a clone of the context. Counts the creation.
    async fn create((counters,): Self::Dependencies, ctx: &ExecutionContext) -> Result<Self> {
        counters.attempts.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        Ok(Self {
            _ctx: ctx.clone(),
            counters,
        })
    }
}

impl Drop for Holder {
    /// Counts the drop.
    fn drop(&mut self) {
        self.counters.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    /// The context a handler kept, for a test that uses it after the request.
    static KEPT: RefCell<Option<ExecutionContext>> = const { RefCell::new(None) };
}

/// Controller whose routes a test builds with a closure.
struct Custom;

impl Controller for Custom {
    type Injectables = Arc<dyn Fn() -> ControllerBuilder<Custom> + Send + Sync>;

    /// Builds the routes with the closure of the test.
    fn routes(build: Self::Injectables) -> ControllerBuilder<Self> {
        build()
    }
}

/// Compiles the routes that `build` declares.
fn compile_custom(
    build: impl Fn() -> ControllerBuilder<Custom> + Send + Sync + 'static,
) -> Vec<CompiledRoute> {
    let mut module = ModuleBuilder::new::<Empty>();
    module.controller(&Arc::new(Custom), Arc::new(build));
    let (globals, settings) = (Enhancers::default(), RouteSettings::default());
    compile_routes(std::slice::from_ref(&module), &[], &globals, &settings)
        .unwrap()
        .routes
}

/// Creates the counters and the provider of `Holder`.
async fn holders() -> (Arc<Counters>, Arc<RequestProvider<Holder>>) {
    let counters = Arc::new(Counters::default());
    let provider = RequestProvider::<Holder>::inject((counters.clone(),)).await;
    (counters, Arc::new(provider.unwrap()))
}

/// RS8-a: an instance that keeps the context is still dropped when the pipeline is done, for HTTP and for a message.
#[tokio::test]
async fn rs8_a_a_class_that_keeps_the_context_is_released() {
    let (counters, provider) = holders().await;
    let source = provider.clone();
    let routes = compile_custom(move || {
        let handler = |_: Arc<Custom>, _held: Arc<Holder>| async { Ok::<_, Exception>(()) };
        let params = (request_scoped(source.clone()),);
        ControllerBuilder::new("held").route(RouteBuilder::get("").params(params).handler(handler))
    });
    for _ in 0..3 {
        send(&routes[0], &[]).await;
    }
    assert_eq!(counters.attempts.load(Ordering::SeqCst), 3);
    assert_eq!(counters.dropped.load(Ordering::SeqCst), 3);
    let mut module = ModuleBuilder::new::<Empty>();
    let source = provider.clone();
    let build: Arc<dyn Fn() -> ControllerBuilder<Custom> + Send + Sync> = Arc::new(move || {
        let route = RouteBuilder::for_transport(ContextType::Rpc, Subject);
        let handler = |_: Arc<Custom>, _held: Arc<Holder>| async { Ok::<_, Exception>(()) };
        ControllerBuilder::new("messages").route(
            route
                .params((request_scoped(source.clone()),))
                .handler(handler),
        )
    });
    module.controller(&Arc::new(Custom), build);
    let globals = Enhancers::default();
    let registry = HandlerRegistry {
        modules: std::slice::from_ref(&module),
        globals: &globals,
    };
    let handlers = registry
        .compile::<Subject>(&GlobalEnhancers::default(), false)
        .unwrap();
    let host = ArgumentsHost::rpc(RpcMessage::new("p", Value::Null));
    handlers[0].pipeline().dispatch(host).await.unwrap();
    assert_eq!(counters.attempts.load(Ordering::SeqCst), 4);
    assert_eq!(counters.dropped.load(Ordering::SeqCst), 4);
}

/// Guard that creates the instance and then never finishes, as a request whose client has left.
struct Stuck(Arc<RequestProvider<Holder>>);

impl CanActivate for Stuck {
    /// Asks for the instance, then waits for ever.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let _held = self.0.get(ctx).await?;
        std::future::pending().await
    }
}

/// RS8-b: when the future of the pipeline is dropped before it ends, the instances are released.
#[tokio::test]
async fn rs8_b_a_dropped_pipeline_releases_the_instances() {
    let (counters, provider) = holders().await;
    let guard = provider.clone();
    let routes = compile_custom(move || {
        let route = RouteBuilder::get("").use_guards(Stuck(guard.clone()));
        ControllerBuilder::new("stuck")
            .route(route.handler(|_: Arc<Custom>| async { Ok::<_, Exception>(()) }))
    });
    let uri = routes[0].path().parse().unwrap();
    let request = HttpRequest::new(
        Method::GET,
        uri,
        HeaderMap::new(),
        Vec::new(),
        Body::empty(),
        0,
    );
    let running = routes[0].dispatch_http(ArgumentsHost::http(request));
    tokio::select! {
        biased;
        _ = running => unreachable!("the guard never ends"),
        () = async { for _ in 0..10 { tokio::task::yield_now().await; } } => {}
    }
    assert_eq!(counters.attempts.load(Ordering::SeqCst), 1);
    assert_eq!(counters.dropped.load(Ordering::SeqCst), 1);
}

/// RS8-c: a task that holds the context after the pipeline is done still gets instances, but they are not stored in
/// the host again, so each call creates one, and none outlives its `Arc`.
#[tokio::test]
async fn rs8_c_get_after_the_release_does_not_store() {
    let (counters, provider) = holders().await;
    let routes = compile_custom(|| {
        let handler = |_: Arc<Custom>, ctx: ExecutionContext| async move {
            KEPT.set(Some(ctx));
            Ok::<_, Exception>(())
        };
        let params = (context(),);
        ControllerBuilder::new("kept").route(RouteBuilder::get("").params(params).handler(handler))
    });
    send(&routes[0], &[]).await;
    let ctx = KEPT.take().unwrap();
    let (first, second) = (
        provider.get(&ctx).await.unwrap(),
        provider.get(&ctx).await.unwrap(),
    );
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(counters.attempts.load(Ordering::SeqCst), 2);
    drop((first, second));
    assert_eq!(counters.dropped.load(Ordering::SeqCst), 2);
}

/// Guard that asks two providers of the same class for their instances and records whether they are the same.
struct Pair(Arc<RequestProvider<Tenant>>, Arc<RequestProvider<Tenant>>);

impl CanActivate for Pair {
    /// Records whether the two instances are one.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let (first, second) = (self.0.get(ctx).await?, self.1.get(ctx).await?);
        let again = self.0.get(ctx).await?;
        record(format!(
            "same {} again {}",
            Arc::ptr_eq(&first, &second),
            Arc::ptr_eq(&first, &again)
        ));
        Ok(true)
    }
}

/// RS1-d: two providers of one class, with their own dependencies, give two instances in one request, and each one
/// gives the same instance every time.
#[tokio::test]
async fn rs1_d_the_slot_belongs_to_the_provider() {
    let (one, two) = (world(false).await, world(false).await);
    let routes = compile_custom(move || {
        let pair = Pair(one.tenants.clone(), two.tenants.clone());
        let handler = |_: Arc<Custom>| async { Ok::<_, Exception>(()) };
        ControllerBuilder::new("pair")
            .route(RouteBuilder::get("").use_guards(pair).handler(handler))
    });
    let (_, log) = send(&routes[0], &[("x-tenant", "acme")]).await;
    assert_eq!(log, ["same false again true"]);
}

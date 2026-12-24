//! Request scope (RS) of pravel 0.6, in macro form, through the Axum platform and one message transport.
//!
//! NestJS creates a request-scoped provider per request and drops it afterwards (`docs.nestjs.com/fundamentals/
//! injection-scopes`). Pravel does it with a singleton `RequestProvider<T>` that caches the instance in the
//! extensions of the request (spec 8.2), so these tests check the rules of spec 8.4: RS-R1 to RS-R5 and RS-R7.
//! The order of the steps follows P6 and P7 of the `execution-pipeline` skill, which these tests did not cover
//! for request-scoped arguments before.
//!
//! Every test creates its own application and runs on its own thread, so the journal of `record` and the
//! counters are its own.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    collections::VecDeque,
    pin::Pin,
    sync::{
        Arc as StdArc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
};

use axum::Router;
use futures_core::Stream;
use pravel::{
    BoxFuture, MessageEvent, MessageRouter, RequestScoped, RunningServer, ShutdownHandle,
    Transport, prelude::*,
};
use pravel_parity::*;
use pravel_testing::{Test, request};
use serde_json::json;
use tokio::sync::{Notify, oneshot};

/// What one application has done with its request-scoped values.
#[derive(Default)]
struct Counters {
    /// Calls to `TenantDb::new`, failed ones too.
    attempts: AtomicUsize,
    /// Instances that were built.
    created: AtomicUsize,
    /// Instances that were dropped.
    dropped: AtomicUsize,
}

impl Counters {
    /// Returns the attempts, the instances created and the instances dropped.
    fn read(&self) -> (usize, usize, usize) {
        let get = |counter: &AtomicUsize| counter.load(Ordering::SeqCst);
        (get(&self.attempts), get(&self.created), get(&self.dropped))
    }
}

thread_local! {
    /// Woken when a [`TenantDb`] of this thread is dropped.
    static DROPPED: StdArc<Notify> = StdArc::new(Notify::new());
}

/// The tenant of the current request.
struct TenantDb {
    tenant: String,
    number: usize,
    counters: Arc<Counters>,
}

impl Drop for TenantDb {
    /// Counts the drop and wakes whoever waits for it.
    fn drop(&mut self) {
        self.counters.dropped.fetch_add(1, Ordering::SeqCst);
        record(format!("drop {}", self.number));
        DROPPED.with(|signal| signal.notify_waiters());
    }
}

impl OnModuleInit for TenantDb {
    /// Records the call. Nothing calls it, because the instances of a request are not providers (RS-R7).
    async fn on_module_init(&self) -> Result<()> {
        record("TenantDb on_module_init");
        Ok(())
    }
}

impl OnApplicationShutdown for TenantDb {
    /// Records the call. Nothing calls it (RS-R7).
    async fn on_application_shutdown(&self, _: Option<ShutdownSignal>) -> Result<()> {
        record("TenantDb on_application_shutdown");
        Ok(())
    }
}

#[injectable(scope = REQUEST)]
impl TenantDb {
    /// Reads the tenant from the header `x-tenant`. Fails with 400 without it, and with 409 at the first attempt of
    /// an application when the header `x-fail-first` is there. Gives the other tasks that ask at the same time a
    /// chance to run before the instance exists.
    async fn new(#[context] ctx: &ExecutionContext, counters: Arc<Counters>) -> Result<Self> {
        let attempt = counters.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        record(format!("create attempt {attempt}"));
        tokio::task::yield_now().await;
        let request = ctx.switch_to_http()?.get_request();
        let headers = request.headers();
        if attempt == 1 && headers.contains_key("x-fail-first") {
            return Err(ConflictException::new("first attempt").into());
        }
        let tenant = headers.get("x-tenant");
        let tenant = tenant.ok_or_else(|| BadRequestException::new("no tenant"))?;
        let tenant = tenant.to_str().unwrap_or_default().to_owned();
        let number = counters.created.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(Self {
            tenant,
            number,
            counters,
        })
    }
}

/// A request-scoped class that depends on another one.
struct TenantRepo {
    db: Arc<TenantDb>,
}

#[injectable(scope = REQUEST)]
impl TenantRepo {
    /// Takes the tenant of the same request. Fails when there is none.
    async fn new(
        tenants: Arc<RequestProvider<TenantDb>>,
        #[context] ctx: &ExecutionContext,
    ) -> Result<Self> {
        Ok(Self {
            db: tenants.get(ctx).await?,
        })
    }
}

/// A stream of events that holds on to what it was given, and waits for ever after its items.
struct Feed {
    items: VecDeque<Result<MessageEvent>>,
    waits: bool,
    _held: Option<Arc<TenantDb>>,
}

impl Stream for Feed {
    type Item = Result<MessageEvent>;

    /// Gives the next item. Ends, or stays pending, when there are none.
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.items.pop_front() {
            Some(item) => Poll::Ready(Some(item)),
            None if self.waits => Poll::Pending,
            None => Poll::Ready(None),
        }
    }
}

/// Guard that reads the tenant and records the address of the instance.
#[injectable]
struct TenantGuard {
    tenants: Arc<RequestProvider<TenantDb>>,
}

impl CanActivate for TenantGuard {
    /// Records the instance and allows the request. Fails when there is no tenant.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let tenant = self.tenants.get(ctx).await?;
        record(format!("guard {:p}", Arc::as_ptr(&tenant)));
        Ok(true)
    }
}

/// Guard that asks for the tenant and lets the request through even when that fails.
#[injectable]
struct Lenient {
    tenants: Arc<RequestProvider<TenantDb>>,
}

impl CanActivate for Lenient {
    /// Records whether the creation worked. Always allows.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let outcome = self.tenants.get(ctx).await;
        record(format!("lenient ok={}", outcome.is_ok()));
        Ok(true)
    }
}

/// Interceptor that asks for the tenant from eight tasks at once.
#[injectable]
struct Prefetch {
    tenants: Arc<RequestProvider<TenantDb>>,
}

impl Interceptor for Prefetch {
    /// Spawns the tasks, waits for them, and records whether they all got the same instance.
    async fn intercept(&self, ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let (tenants, ctx) = (self.tenants.clone(), ctx.clone());
            tasks.push(tokio::spawn(async move { tenants.get(&ctx).await }));
        }
        let mut found = Vec::new();
        for task in tasks {
            found.push(task.await.unwrap()?);
        }
        let first = found.first().cloned();
        let same = first.is_some_and(|first| found.iter().all(|other| Arc::ptr_eq(&first, other)));
        record(format!("prefetch same={same}"));
        next.handle().await
    }
}

/// Controller with request-scoped arguments.
#[injectable]
struct TenantsController;

#[controller("t")]
impl TenantsController {
    /// Describes the tenant.
    #[get("one")]
    fn one(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        format!("{} {}", db.tenant, db.number)
    }

    /// Asks for nothing.
    #[get("none")]
    fn none(&self) -> &'static str {
        "none"
    }

    /// Reads the tenant in a guard and in the handler.
    #[get("guarded")]
    #[use_guards(TenantGuard)]
    fn guarded(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        record(format!("handler {:p}", Arc::as_ptr(&db)));
        db.number.to_string()
    }

    /// Takes the tenant and a class that shares it.
    #[get("repo")]
    fn repo(
        &self,
        #[request_scoped] db: Arc<TenantDb>,
        #[request_scoped] repo: Arc<TenantRepo>,
    ) -> String {
        format!("{} {}", db.number, Arc::ptr_eq(&db, &repo.db))
    }

    /// Reads the tenant inside an interceptor.
    #[get("observed")]
    #[use_interceptors(Step<'I', 1>)]
    fn observed(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        record("handler");
        db.number.to_string()
    }

    /// A guard that ignores a failed creation, then the handler asks again.
    #[get("lenient")]
    #[use_guards(Lenient)]
    fn lenient(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        db.number.to_string()
    }

    /// Eight tasks of an interceptor ask at once.
    #[get("prefetch")]
    #[use_interceptors(Prefetch)]
    fn prefetch(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        db.number.to_string()
    }

    /// Lets other requests run between the creation and the answer.
    #[get("slow")]
    async fn slow(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
        format!("{} {}", db.tenant, db.number)
    }

    /// An event stream that does not keep the instance.
    #[sse("sse")]
    async fn sse(&self, #[request_scoped] db: Arc<TenantDb>) -> Result<Reply> {
        let events = vec![MessageEvent::new(db.number)];
        Reply::sse(Feed {
            items: events.into(),
            waits: false,
            _held: None,
        })
        .await
    }

    /// An event stream that never ends and keeps the instance.
    #[sse("sse_keep")]
    async fn sse_keep(&self, #[request_scoped] db: Arc<TenantDb>) -> Result<Reply> {
        let events = vec![MessageEvent::new(db.number)];
        Reply::sse(Feed {
            items: events.into(),
            waits: true,
            _held: Some(db),
        })
        .await
    }
}

/// Provides everything the routes need.
#[module(
    controllers = [TenantsController],
    providers = [
        { provide: Counters, use_value: Counters::default() },
        RequestProvider<TenantDb>,
        RequestProvider<TenantRepo>,
    ],
    exports = [Counters],
)]
struct TenantsModule;

/// The same with a global filter that answers every exception.
#[module(
    controllers = [TenantsController],
    providers = [
        { provide: Counters, use_value: Counters::default() },
        RequestProvider<TenantDb>,
        RequestProvider<TenantRepo>,
        { provide: APP_FILTER, use_class: Step<'F', 1> },
    ],
    exports = [Counters],
)]
struct FilteredTenantsModule;

/// Starts `M`. Returns its request service and its counters, with an empty journal.
async fn boot<M: Module + Export<Counters>>() -> (Router, Arc<Counters>) {
    let mut app = launch::<M>().await;
    let router = start(&mut app).await;
    let counters = app.get::<Counters>();
    start_journal();
    (router, counters)
}

/// Sends `GET path` as a tenant.
async fn get_as(router: &Router, path: &str, tenant: &str) -> Answer {
    call("GET", path)
        .header("x-tenant", tenant)
        .send(router)
        .await
}

/// RS1-a and RS1-c: each request that asks gets its own instance with its tenant, and a route that does not ask
/// creates none (RS-R1).
#[tokio::test]
async fn rs1_a_one_instance_per_request() {
    let (router, counters) = boot::<TenantsModule>().await;
    assert_eq!(get_as(&router, "/t/none", "a").await.plain(), (200, "none"));
    assert_eq!(counters.read(), (0, 0, 0));
    assert_eq!(get_as(&router, "/t/one", "a").await.plain(), (200, "a 1"));
    assert_eq!(get_as(&router, "/t/one", "b").await.plain(), (200, "b 2"));
    assert_eq!(counters.read().1, 2);
}

/// RS1-b and RS5: a guard and the handler share one instance, and so does a request-scoped class that depends on
/// the same type through `RequestProvider::get`. It is created once.
#[tokio::test]
async fn rs1_b_shared_inside_a_request() {
    let (router, counters) = boot::<TenantsModule>().await;
    assert_eq!(get_as(&router, "/t/guarded", "a").await.plain(), (200, "1"));
    let events = take_journal();
    let (guard, handler) = (events.get(1).unwrap(), events.get(2).unwrap());
    assert_eq!(
        guard.strip_prefix("guard "),
        handler.strip_prefix("handler "),
        "{events:?}"
    );
    assert_eq!(counters.read().1, 1);
    assert_eq!(
        get_as(&router, "/t/repo", "a").await.plain(),
        (200, "2 true")
    );
    assert_eq!(counters.read().1, 2);
}

/// RS2 (RS-R2): the instance is dropped when the request ends, not before. Three requests, three drops.
#[tokio::test]
async fn rs2_a_dropped_at_the_end_of_the_request() {
    let (router, counters) = boot::<TenantsModule>().await;
    for tenant in ["a", "b", "c"] {
        let answer = get_as(&router, "/t/slow", tenant).await;
        assert_eq!(answer.status.as_u16(), 200);
        let (_, created, dropped) = counters.read();
        assert_eq!(created, dropped, "{tenant}");
    }
    assert_eq!(counters.read(), (3, 3, 3));
    assert_eq!(
        take_journal()
            .iter()
            .filter(|e| e.starts_with("drop"))
            .count(),
        3
    );
}

/// RS2: a request that fails also drops what it created.
#[tokio::test]
async fn rs2_b_dropped_when_the_request_fails() {
    let (router, counters) = boot::<TenantsModule>().await;
    let answer = call("GET", "/t/one")
        .header("x-tenant", "a")
        .header("x-fail-first", "yes")
        .send(&router)
        .await;
    assert_eq!(answer.status.as_u16(), 409);
    assert_eq!(counters.read(), (1, 0, 0));
    assert_eq!(get_as(&router, "/t/one", "a").await.plain(), (200, "a 1"));
    assert_eq!(counters.read(), (2, 1, 1));
}

/// RS2 with an event stream that does not keep the instance (RS-R2: dropped with the host of the request): the
/// instance is gone once the response has been read.
#[tokio::test]
async fn rs2_c_an_event_stream_that_does_not_keep_it() {
    let (router, counters) = boot::<TenantsModule>().await;
    let answer = get_as(&router, "/t/sse", "a").await;
    assert_eq!(answer.plain(), (200, "id: 1\ndata: 1\n\n"));
    assert_eq!(counters.read(), (1, 1, 1));
}

/// An application that listens on a socket.
struct Live {
    address: std::net::SocketAddr,
    handle: ShutdownHandle,
    task: tokio::task::JoinHandle<Result<(), AppError>>,
}

impl Live {
    /// Starts serving `app` on port 0 of the loopback address.
    async fn start<M: Module>(mut app: App<M, AxumAdapter>) -> Self {
        app.init().await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        Self {
            address: listener.local_addr().unwrap(),
            handle: app.shutdown_handle(),
            task: tokio::spawn(app.listen(listener)),
        }
    }

    /// Stops the application and waits until `listen` returns.
    async fn stop(self) {
        self.handle.shutdown();
        within("listen returns", self.task).await.unwrap().unwrap();
    }
}

/// Reads from `client` until `needle` has come.
async fn read_until(client: &mut tokio::net::TcpStream, needle: &str) {
    use tokio::io::AsyncReadExt;
    let mut received = String::new();
    let mut chunk = [0_u8; 1024];
    while !received.contains(needle) {
        let count = within("the stream", client.read(&mut chunk)).await.unwrap();
        assert!(count > 0, "closed before {needle:?}: {received:?}");
        received.push_str(&String::from_utf8_lossy(&chunk[..count]));
    }
}

/// RS2 with an event stream that keeps the instance, and a client that leaves (RS-R2, "unless user code keeps a
/// clone"): the instance lives as long as the stream, and the stream is dropped when the client goes away.
#[tokio::test]
async fn rs2_d_a_client_that_leaves_drops_the_instance() {
    let mut app = launch::<TenantsModule>().await;
    let counters = app.get::<Counters>();
    app.set_shutdown_timeout(Some(std::time::Duration::from_millis(200)));
    let live = Live::start(app).await;
    let mut client = connect_as(live.address, "/t/sse_keep", "a").await;
    read_until(&mut client, "data: 1\n\n").await;
    assert_eq!(counters.read(), (1, 1, 0));
    drop(client);
    let dropped = DROPPED.with(StdArc::clone);
    while counters.read().2 == 0 {
        within("instance dropped", dropped.notified()).await;
    }
    assert_eq!(counters.read(), (1, 1, 1));
    live.stop().await;
}

/// Opens a connection and sends `GET path` with a tenant, without reading the answer.
async fn connect_as(
    address: std::net::SocketAddr,
    path: &str,
    tenant: &str,
) -> tokio::net::TcpStream {
    use tokio::io::AsyncWriteExt;
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: test\r\nx-tenant: {tenant}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

/// RS3-a: `create` fails inside a guard: the error goes to the filters of the route and the handler does not run.
/// Without a filter the answer is the exception's own.
#[tokio::test]
async fn rs3_a_a_creation_that_fails_in_a_guard() {
    let (router, _) = boot::<FilteredTenantsModule>().await;
    let answer = call("GET", "/t/guarded").send(&router).await;
    assert_eq!(answer.plain().1, "filter F1");
    assert_eq!(take_journal(), ["create attempt 1", "filter F1"]);
    let (router, _) = boot::<TenantsModule>().await;
    let answer = call("GET", "/t/guarded").send(&router).await;
    let body = json!({ "message": "no tenant", "error": "Bad Request", "statusCode": 400 });
    assert_eq!(answer.json(), (400, body));
    assert_eq!(take_journal(), ["create attempt 1"]);
}

/// RS3-b and P6: `create` fails in an argument. It runs after the "before" part of the interceptor, the error
/// passes back through the interceptor, and then the filter answers. The handler does not run.
#[tokio::test]
async fn rs3_b_a_creation_that_fails_in_an_argument() {
    let (router, _) = boot::<FilteredTenantsModule>().await;
    let answer = call("GET", "/t/observed").send(&router).await;
    assert_eq!(answer.plain().1, "filter F1");
    assert_eq!(
        take_journal(),
        ["before I1", "create attempt 1", "after I1", "filter F1"]
    );
}

/// RS3-b, the good case, so that the order above is not an accident of failing: the argument is created after the
/// interceptor's "before" part and before the handler.
#[tokio::test]
async fn rs3_b_a_creation_in_an_argument_follows_the_interceptors() {
    let (router, _) = boot::<TenantsModule>().await;
    assert_eq!(
        get_as(&router, "/t/observed", "a").await.plain(),
        (200, "1")
    );
    assert_eq!(
        take_journal(),
        [
            "before I1",
            "create attempt 1",
            "handler",
            "after I1",
            "drop 1"
        ]
    );
}

/// RS3-c: a failed creation is not cached. A guard that ignores the failure, then the handler, make two attempts
/// in one request, and the second one is the instance the handler gets.
#[tokio::test]
async fn rs3_c_a_failed_creation_is_tried_again() {
    let (router, counters) = boot::<TenantsModule>().await;
    let answer = call("GET", "/t/lenient")
        .header("x-tenant", "a")
        .header("x-fail-first", "yes")
        .send(&router)
        .await;
    assert_eq!(answer.plain(), (200, "1"));
    assert_eq!(counters.read(), (2, 1, 1));
    let events = take_journal();
    assert_eq!(events.first().map(String::as_str), Some("create attempt 1"));
    assert!(
        events.contains(&"lenient ok=false".to_owned()),
        "{events:?}"
    );
}

/// RS4 (RS-R4): eight tasks that an interceptor spawns ask at once while the creation is still waiting: one
/// instance, the same for all of them and for the handler.
#[tokio::test]
async fn rs4_concurrent_first_uses_create_once() {
    let (router, counters) = boot::<TenantsModule>().await;
    assert_eq!(
        get_as(&router, "/t/prefetch", "a").await.plain(),
        (200, "1")
    );
    assert_eq!(counters.read(), (1, 1, 1));
    assert!(take_journal().contains(&"prefetch same=true".to_owned()));
}

/// RS4 on several threads, so that the tasks really overlap.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rs4_b_on_several_threads() {
    let mut app = launch::<TenantsModule>().await;
    let router = start(&mut app).await;
    let counters = app.get::<Counters>();
    for round in 1..=20 {
        let answer = get_as(&router, "/t/prefetch", "a").await;
        assert_eq!(answer.plain(), (200, round.to_string().as_str()));
    }
    assert_eq!(counters.read(), (20, 20, 20));
}

/// Two requests at once with different tenants never see each other's instance, on one thread and on several.
#[tokio::test]
async fn rs_r1_b_requests_at_once_stay_apart() {
    let (router, counters) = boot::<TenantsModule>().await;
    let (a, b) = tokio::join!(
        get_as(&router, "/t/slow", "a"),
        get_as(&router, "/t/slow", "b")
    );
    assert!(a.text().starts_with("a "), "{}", a.text());
    assert!(b.text().starts_with("b "), "{}", b.text());
    assert_ne!(a.text(), b.text());
    assert_eq!(counters.read(), (2, 2, 2));
}

/// Fifty requests at once on four threads: every answer carries the tenant that asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rs_r1_c_many_requests_at_once() {
    let mut app = launch::<TenantsModule>().await;
    let router = start(&mut app).await;
    let counters = app.get::<Counters>();
    let mut tasks = Vec::new();
    for index in 0..50 {
        let router = router.clone();
        tasks.push(tokio::spawn(async move {
            let tenant = format!("tenant{index}");
            let answer = get_as(&router, "/t/slow", &tenant).await;
            (tenant, answer.text().to_owned())
        }));
    }
    let mut numbers = Vec::new();
    for task in tasks {
        let (tenant, text) = task.await.unwrap();
        let (seen, number) = text.split_once(' ').unwrap();
        assert_eq!(seen, tenant);
        numbers.push(number.parse::<usize>().unwrap());
    }
    numbers.sort_unstable();
    assert_eq!(numbers, (1..=50).collect::<Vec<_>>());
    assert_eq!(counters.read(), (50, 50, 50));
}

/// RS-R7 (NestJS: `getInstancesGroupedByHierarchyLevel` skips instances that are not static): the hooks of a
/// request-scoped class never run, at startup or at shutdown.
#[tokio::test]
async fn rs_r7_no_hooks_on_request_scoped_values() {
    let mut app = launch::<TenantsModule>().await;
    let router = start(&mut app).await;
    get_as(&router, "/t/one", "a").await;
    app.close().await.unwrap();
    assert!(
        take_journal()
            .iter()
            .all(|event| !event.starts_with("TenantDb"))
    );
}

/// A request-scoped value for the testing module to replace.
#[tokio::test]
async fn override_a_request_provider() {
    let fake = Arc::new(Counters::default());
    let provider = RequestProvider::<TenantDb>::inject((fake.clone(),))
        .await
        .unwrap();
    let testing = Test::create_testing_module::<TenantsModule>()
        .override_provider::<RequestProvider<TenantDb>>()
        .use_value(Arc::new(provider))
        .compile()
        .await
        .unwrap();
    let real = testing.get::<Counters>().unwrap();
    let mut app = testing.create_application();
    app.init().await.unwrap();
    let answer = request(&app)
        .get("/t/one")
        .header("x-tenant", "t")
        .send()
        .await
        .unwrap();
    assert_eq!(
        (answer.status, answer.text()),
        (StatusCode::OK, "t 1".to_owned())
    );
    assert_eq!(real.read(), (0, 0, 0));
    assert_eq!(fake.read(), (1, 1, 1));
}

/// A request-scoped class that implements the trait by hand (spec 8.3).
struct HandDb {
    tenant: String,
    number: usize,
}

impl RequestScoped for HandDb {
    type Dependencies = (Arc<Counters>,);

    /// Reads the tenant from `x-tenant`. Fails with 400 without it.
    async fn create((counters,): Self::Dependencies, ctx: &ExecutionContext) -> Result<Self> {
        let request = ctx.switch_to_http()?.get_request();
        let tenant = request.headers().get("x-tenant");
        let tenant = tenant.ok_or_else(|| BadRequestException::new("no tenant"))?;
        Ok(Self {
            tenant: tenant.to_str().unwrap_or_default().to_owned(),
            number: counters.created.fetch_add(1, Ordering::SeqCst) + 1,
        })
    }
}

/// RS7: the builder form of spec 8.3 gives the answers of RS1-a: two instances with the tenant of each request,
/// and the same 400 without a tenant.
#[tokio::test]
async fn rs7_builder_form() {
    let counters = Arc::new(Counters::default());
    let provider = RequestProvider::<HandDb>::inject((counters.clone(),))
        .await
        .unwrap();
    let route = RouteBuilder::get("one")
        .params((request_scoped(Arc::new(provider)),))
        .handler(|_: Arc<TestController>, db: Arc<HandDb>| async move {
            Ok::<_, Exception>(format!("{} {}", db.tenant, db.number))
        });
    let router = router(ControllerBuilder::new("t").route(route)).await;
    assert_eq!(get_as(&router, "/t/one", "a").await.plain(), (200, "a 1"));
    assert_eq!(get_as(&router, "/t/one", "b").await.plain(), (200, "b 2"));
    let answer = call("GET", "/t/one").send(&router).await;
    let body = json!({ "message": "no tenant", "error": "Bad Request", "statusCode": 400 });
    assert_eq!(answer.json(), (400, body));
    assert_eq!(counters.created.load(Ordering::SeqCst), 2);
}

/// A request-scoped value for one message.
struct Ticket(usize);

impl Drop for Ticket {
    /// Records the drop.
    fn drop(&mut self) {
        record(format!("drop ticket {}", self.0));
    }
}

#[injectable(scope = REQUEST)]
impl Ticket {
    /// Takes the next number.
    fn new(created: Arc<Counters>) -> Self {
        let number = created.created.fetch_add(1, Ordering::SeqCst) + 1;
        record(format!("ticket {number}"));
        Self(number)
    }
}

/// Controller for messages.
#[injectable]
struct TicketsController;

#[controller]
impl TicketsController {
    /// Compares two arguments of one message.
    #[message_pattern("ticket")]
    fn ticket(
        &self,
        #[request_scoped] a: Arc<Ticket>,
        #[request_scoped] b: Arc<Ticket>,
    ) -> (usize, bool) {
        (a.0, Arc::ptr_eq(&a, &b))
    }
}

/// Lists the controller.
#[module(
    controllers = [TicketsController],
    providers = [{ provide: Counters, use_value: Counters::default() }, RequestProvider<Ticket>],
)]
struct TicketsModule;

/// Transport that hands its router to the test instead of opening a port.
struct Memory(oneshot::Sender<MessageRouter>);

impl Transport for Memory {
    /// Passes the router on, then waits for the shutdown. Never fails.
    async fn listen(
        self,
        router: MessageRouter,
        shutdown: BoxFuture<'static, ()>,
    ) -> std::io::Result<RunningServer> {
        let _ = self.0.send(router);
        Ok(Box::pin(async {
            shutdown.await;
            Ok(())
        }))
    }
}

/// RS6 (RS-R5): each message has its own instance, shared by the two arguments of that message, and it is dropped
/// when the message has been answered.
#[tokio::test]
async fn rs6_one_instance_per_message() {
    start_journal();
    let (sender, receiver) = oneshot::channel();
    let app = Factory::create_microservice::<TicketsModule>(Memory(sender))
        .await
        .unwrap();
    tokio::spawn(app.listen());
    let router = receiver.await.unwrap();
    for number in [1, 2] {
        let answer = router
            .request(&"ticket".into(), pravel::Value::Null, ())
            .await;
        assert_eq!(answer.unwrap(), json!([number, true]));
    }
    assert_eq!(
        take_journal(),
        ["ticket 1", "drop ticket 1", "ticket 2", "drop ticket 2"]
    );
}

//! `#[injectable(scope = REQUEST)]` and `#[request_scoped]`, compiled and run.

#![deny(warnings)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

use axum::Router;
use common::{Answer, request, send, service};
use pravel::{BoxFuture, MessageRouter, RunningServer, Transport, prelude::*};
use tokio::sync::oneshot;

/// Counts the values created by one application.
#[derive(Default)]
struct Created(AtomicUsize);

/// The tenant of the current request.
struct TenantDb {
    tenant: String,
    number: usize,
}

#[injectable(scope = REQUEST)]
impl TenantDb {
    /// Reads the tenant from the header `x-tenant`. Fails with 400 without the header.
    async fn new(#[context] ctx: &ExecutionContext, created: Arc<Created>) -> Result<Self> {
        let request = ctx.switch_to_http()?.get_request();
        let tenant = request.headers().get("x-tenant");
        let tenant = tenant.ok_or_else(|| BadRequestException::new("no tenant"))?;
        Ok(Self {
            tenant: tenant.to_str().unwrap_or_default().to_owned(),
            number: created.0.fetch_add(1, Ordering::Relaxed) + 1,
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

/// A generic request-scoped class without the context, whose constructor cannot fail.
struct Seen<T> {
    values: Mutex<Vec<T>>,
}

#[injectable(scope = REQUEST)]
impl<T: Send + 'static> Seen<T> {
    /// Creates an empty list.
    fn new() -> Self {
        Self {
            values: Mutex::new(Vec::new()),
        }
    }
}

/// Guard that reads the tenant before the handler.
#[injectable]
struct TenantGuard {
    tenants: Arc<RequestProvider<TenantDb>>,
    seen: Arc<RequestProvider<Seen<usize>>>,
}

impl CanActivate for TenantGuard {
    /// Notes the number of the tenant and allows the request. Fails without a tenant.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let tenant = self.tenants.get(ctx).await?;
        let seen = self.seen.get(ctx).await?;
        seen.values.lock().unwrap().push(tenant.number);
        Ok(true)
    }
}

/// Controller with request-scoped arguments.
#[injectable]
struct CatsController;

#[controller("cats")]
impl CatsController {
    /// Describes the tenant.
    #[get]
    fn find_all(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        format!("{} {}", db.tenant, db.number)
    }

    /// Compares the values of the guard and of the handler.
    #[get("guarded/:id")]
    #[use_guards(TenantGuard)]
    fn guarded(
        &self,
        id: u8,
        #[request_scoped] seen: Arc<Seen<usize>>,
        #[request_scoped] db: Arc<TenantDb>,
        #[request_scoped] repo: Arc<TenantRepo>,
    ) -> String {
        let seen = seen.values.lock().unwrap();
        format!("{id} {seen:?} {} {}", db.number, Arc::ptr_eq(&db, &repo.db))
    }

    /// Asks for nothing.
    #[get("plain")]
    fn plain(&self, #[context] _ctx: ExecutionContext) {}

    /// Returns how many values exist.
    #[get("count")]
    fn count(&self, #[request_scoped] counter: Arc<Counter>) -> usize {
        counter.0
    }
}

/// Reads [`Created`] for a handler.
struct Counter(usize);

#[injectable(scope = REQUEST)]
impl Counter {
    /// Reads the number.
    fn new(created: Arc<Created>) -> Self {
        Self(created.0.load(Ordering::Relaxed))
    }
}

/// Provides everything.
#[module(
    controllers = [CatsController],
    providers = [
        { provide: Created, use_value: Created::default() },
        RequestProvider<TenantDb>,
        RequestProvider<TenantRepo>,
        RequestProvider<Seen<usize>>,
        RequestProvider<Counter>,
    ],
)]
struct CatsModule;

/// Sends `GET path` for a tenant.
async fn get_as(http: &Router, path: &str, tenant: &str) -> Answer {
    send(http, request("GET", path, "", &[("x-tenant", tenant)])).await
}

/// RS1-a, RS1-c and RS3: each request that asks gets its own value, and an error is that of an argument.
#[tokio::test]
async fn rs1_one_value_per_request() {
    let http = service::<CatsModule>().await;
    assert_eq!(get_as(&http, "/cats/plain", "a").await.0, StatusCode::OK);
    assert_eq!(get_as(&http, "/cats/count", "a").await.2, "0");
    assert_eq!(get_as(&http, "/cats", "a").await.2, "a 1");
    assert_eq!(get_as(&http, "/cats", "b").await.2, "b 2");
    let (status, _, body) = send(&http, request("GET", "/cats", "", &[])).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("no tenant"), "{body}");
}

/// RS1-b and RS5: a guard, the handler and another request-scoped class share the value.
#[tokio::test]
async fn rs1_b_shared_in_a_request() {
    let http = service::<CatsModule>().await;
    assert_eq!(
        get_as(&http, "/cats/guarded/7", "a").await.2,
        "7 [1] 1 true"
    );
    assert_eq!(
        get_as(&http, "/cats/guarded/8", "a").await.2,
        "8 [2] 2 true"
    );
}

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

/// Counts one message.
struct Ticket(usize);

#[injectable(scope = REQUEST)]
impl Ticket {
    /// Takes the next number.
    fn new(created: Arc<Created>) -> Self {
        Self(created.0.fetch_add(1, Ordering::Relaxed) + 1)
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
    providers = [{ provide: Created, use_value: Created::default() }, RequestProvider<Ticket>],
)]
struct TicketsModule;

/// RS6: each message has its own value.
#[tokio::test]
async fn rs6_one_value_per_message() {
    let (sender, receiver) = oneshot::channel();
    let app = Factory::create_microservice::<TicketsModule>(Memory(sender)).await;
    tokio::spawn(app.unwrap().listen());
    let router = receiver.await.unwrap();
    for number in [1, 2] {
        let answer = router
            .request(&"ticket".into(), pravel::Value::Null, ())
            .await;
        assert_eq!(answer.unwrap(), serde_json::json!([number, true]));
    }
}

/// Exports the provider, and keeps what it depends on.
#[module(
    providers = [
        { provide: Created, use_value: Created::default() },
        RequestProvider<TenantDb>,
        RequestProvider<TenantRepo>,
    ],
    exports = [RequestProvider<TenantDb>, RequestProvider<TenantRepo>],
)]
struct TenantModule;

/// Controller whose module only imports the provider.
#[injectable]
struct DogsController;

#[controller("dogs")]
impl DogsController {
    /// Takes the value.
    #[get]
    fn find_all(&self, #[request_scoped] db: Arc<TenantDb>) -> String {
        format!("all {} {}", db.tenant, db.number)
    }

    /// Takes the same type, and a class that shares it.
    #[get(":id")]
    fn find_one(
        &self,
        id: u8,
        #[request_scoped] db: Arc<TenantDb>,
        #[request_scoped] repo: Arc<TenantRepo>,
    ) -> String {
        format!(
            "{id} {} {} {}",
            db.tenant,
            db.number,
            Arc::ptr_eq(&db, &repo.db)
        )
    }
}

/// Imports the provider.
#[module(imports = [TenantModule], controllers = [DogsController])]
struct DogsModule;

/// The provider can come from another module, and two handlers can take the same type.
#[tokio::test]
async fn imported_provider_for_two_handlers() {
    let http = service::<DogsModule>().await;
    assert_eq!(get_as(&http, "/dogs", "a").await.2, "all a 1");
    assert_eq!(get_as(&http, "/dogs/5", "b").await.2, "5 b 2 true");
}

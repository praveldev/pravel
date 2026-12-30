//! Tests of the adapter through a real application, in process and over TCP.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::body::Body;
use http_body_util::BodyExt;
use pravel_common::*;
use pravel_core::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

use super::*;

/// Routes under test, as `(method, path)` pairs, given to the controller by the module.
type Paths = &'static [(&'static str, &'static str)];

/// Module whose routes come from a constant, so each test can choose its own.
struct RouteModule<R: RouteList> {
    controller: Arc<Echo<R>>,
    events: Arc<Mutex<Vec<&'static str>>>,
}

/// Supplies the routes of a test.
trait RouteList: Send + Sync + 'static {
    /// Method and path of each route.
    const PATHS: Paths;
}

/// Controller that echoes its route and parameters.
struct Echo<R>(std::marker::PhantomData<R>);

impl<R: RouteList> Module for RouteModule<R> {
    type Imports = ();

    /// Creates the controller.
    async fn create((): ()) -> Result<Self> {
        Ok(Self {
            controller: Arc::new(Echo(std::marker::PhantomData)),
            events: Arc::default(),
        })
    }

    /// Registers the controller and every shutdown hook.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.controller(&self.controller, self.events.clone());
        module.on_module_destroy(self).on_application_shutdown(self);
    }
}

impl<R: RouteList> Export<Mutex<Vec<&'static str>>> for RouteModule<R> {
    /// Hands out the event log.
    fn export(&self) -> Arc<Mutex<Vec<&'static str>>> {
        self.events.clone()
    }
}

impl<R: RouteList> OnModuleDestroy for RouteModule<R> {
    /// Records the phase.
    async fn on_module_destroy(&self) -> Result<()> {
        self.events.lock().unwrap().push("destroy");
        Ok(())
    }
}

impl<R: RouteList> OnApplicationShutdown for RouteModule<R> {
    /// Records the phase.
    async fn on_application_shutdown(&self, _signal: Option<ShutdownSignal>) -> Result<()> {
        self.events.lock().unwrap().push("shutdown");
        Ok(())
    }
}

impl<R: RouteList> Controller for Echo<R> {
    type Injectables = Arc<Mutex<Vec<&'static str>>>;

    /// Declares every route of the list.
    fn routes(events: Self::Injectables) -> ControllerBuilder<Self> {
        R::PATHS
            .iter()
            .fold(ControllerBuilder::new(""), |controller, (method, path)| {
                let route = match *method {
                    "GET" => RouteBuilder::get(path),
                    _ => RouteBuilder::post(path),
                };
                let events = events.clone();
                let echo = move |_: Arc<Self>, ctx: ExecutionContext| {
                    let events = events.clone();
                    async move {
                        let request = ctx.switch_to_http()?.get_request();
                        if let Some(delay) = request.param("delay") {
                            tokio::time::sleep(Duration::from_millis(delay.parse()?)).await;
                            events.lock().unwrap().push("handled");
                        }
                        if *path == "peer" {
                            let peer: Option<std::net::SocketAddr> = ctx.extension();
                            return Ok::<_, Exception>(format!("{peer:?}"));
                        }
                        let layer: Option<u8> = ctx.extension();
                        let id = request.param("id").or(request.param("name"));
                        Ok::<_, Exception>(format!("{path} {id:?} {layer:?}"))
                    }
                };
                controller.route(route.params((context(),)).handler(echo))
            })
    }
}

/// Creates and initializes an application with the routes of `R`.
async fn app<R: RouteList>() -> Result<App<RouteModule<R>, AxumAdapter>, AppError> {
    pravel_core::__private::mark_started();
    let mut app = Factory::create_with_adapter(AxumAdapter::new()).await?;
    app.init().await?;
    Ok(app)
}

/// Sends a request in process. Returns the status, the `Allow` header and the body.
async fn send(router: &Router, method: &str, path: &str) -> (u16, bool, String) {
    let request = Request::builder().method(method).uri(path);
    let request = request.body(Body::empty()).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let allow = response.headers().contains_key("allow");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, allow, String::from_utf8(bytes.to_vec()).unwrap())
}

/// Declares a route list type.
macro_rules! route_list {
    ($name:ident, $paths:expr) => {
        /// Routes of one test.
        struct $name;
        impl RouteList for $name {
            const PATHS: Paths = $paths;
        }
    };
}

route_list!(
    Mixed,
    &[
        ("GET", "a/:id"),
        ("POST", "a/:name"),
        ("GET", "a/me"),
        ("GET", "files/*id"),
        ("GET", ""),
        ("GET", "slow/:delay"),
        ("GET", "peer"),
    ]
);

/// Names, slash variants, priorities, unknown methods and bad encodings.
#[tokio::test]
async fn routing() {
    let router = app::<Mixed>().await.unwrap().get_http_service().unwrap();
    for (method, path, status, body) in [
        ("GET", "/a/1", 200, "a/:id Some(\"1\") None"),
        ("GET", "/a/1/", 200, "a/:id Some(\"1\") None"),
        ("GET", "/a/x%20y", 200, "a/:id Some(\"x y\") None"),
        ("POST", "/a/1", 201, "a/:name Some(\"1\") None"),
        ("GET", "/a/me", 200, "a/me None None"),
        ("GET", "/files/x/y", 200, "files/*id Some(\"x/y\") None"),
        ("GET", "/", 200, " None None"),
        ("HEAD", "/a/me", 200, ""),
    ] {
        let expected = (status, false, body.to_owned());
        assert_eq!(
            send(&router, method, path).await,
            expected,
            "{method} {path}"
        );
    }
    let (status, _, body) = send(&router, "GET", "/a/%ff").await;
    assert_eq!(status, 400, "{body}");
}

/// Unknown paths and unknown methods get the same 404, without an `Allow` header.
#[tokio::test]
async fn unmatched_requests() {
    let router = app::<Mixed>().await.unwrap().get_http_service().unwrap();
    for (method, path) in [("GET", "/missing?x=1"), ("POST", "/a/me"), ("PUT", "/a/1")] {
        let (status, allow, body) = send(&router, method, path).await;
        assert_eq!((status, allow), (404, false), "{method} {path}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["message"], format!("Cannot {method} {path}"));
    }
}

route_list!(Conflict, &[("GET", "a/:id"), ("GET", "a/*id")]);

/// Paths Axum would panic on are reported as errors.
#[tokio::test]
async fn conflicting_paths() {
    let error = app::<Conflict>().await.err().unwrap();
    assert!(
        matches!(&error, AppError::InvalidRoute { path, .. } if path == "/a/*id"),
        "{error}"
    );
}

/// Creates and initializes an application with the routes of `R`, after `add` has added routes to the adapter.
async fn app_with<R: RouteList>(
    add: impl FnOnce(&mut AxumAdapter),
) -> Result<App<RouteModule<R>, AxumAdapter>, AppError> {
    pravel_core::__private::mark_started();
    let mut app = Factory::create_with_adapter(AxumAdapter::new()).await?;
    if let Some(adapter) = app.get_http_adapter_mut() {
        add(adapter);
    }
    app.init().await?;
    Ok(app)
}

/// A handler for the routes added with `add_route`.
fn gateway() -> MethodRouter {
    axum::routing::get(|| async { "gateway" })
}

/// A route added with `add_route` is served beside the routes of the application; other methods of its path are
/// the usual 404, and a wildcard that covers the path does not take it over.
#[tokio::test]
async fn added_routes_are_served() {
    let add = |adapter: &mut AxumAdapter| {
        adapter.add_route("/ws", Method::GET, gateway());
        adapter.add_route("/files", Method::GET, gateway());
        adapter.add_route(
            "/a/me",
            Method::PUT,
            axum::routing::put(|| async { "gateway" }),
        );
    };
    let router = app_with::<Mixed>(add)
        .await
        .unwrap()
        .get_http_service()
        .unwrap();
    for (method, path, status, body) in [
        ("GET", "/ws", 200, "gateway"),
        ("GET", "/ws/", 200, "gateway"),
        ("GET", "/files", 200, "gateway"),
        ("GET", "/files/x/y", 200, "files/*id Some(\"x/y\") None"),
        ("PUT", "/a/me", 200, "gateway"),
        ("GET", "/a/me", 200, "a/me None None"),
        ("POST", "/ws", 404, "Cannot POST /ws"),
    ] {
        let (found, allow, text) = send(&router, method, path).await;
        assert_eq!((found, allow), (status, false), "{method} {path}");
        assert!(text.contains(body), "{method} {path}: {text}");
    }
}

/// A path an application route has for the same method, also with other parameter names, a parameter where the
/// application has a wildcard, and two added routes on one path are errors at `init`, not panics.
#[tokio::test]
async fn added_routes_that_clash_are_errors() {
    type Add = fn(&mut AxumAdapter);
    let cases: [(&str, Add); 4] = [
        ("/a/me", |a| {
            a.add_route("/a/me", Method::GET, gateway());
        }),
        ("/a/:other", |a| {
            a.add_route("/a/:other", Method::GET, gateway());
        }),
        ("/files/:name", |a| {
            a.add_route("/files/:name", Method::GET, gateway());
        }),
        ("/ws", |a| {
            a.add_route("/ws", Method::GET, gateway());
            a.add_route("/ws", Method::GET, gateway());
        }),
    ];
    for (path, add) in cases {
        let error = app_with::<Mixed>(add)
            .await
            .err()
            .unwrap_or_else(|| panic!("{path} was accepted"));
        assert!(
            matches!(&error, AppError::InvalidRoute { path: found, .. } if found == path),
            "{path}: {error}"
        );
    }
}

/// A path without a leading `/` is an `InvalidRoute` at `init`, where Axum would panic; a brace in a path is a
/// literal character, not a capture.
#[tokio::test]
async fn added_routes_with_unusable_paths() {
    for path in ["ws", "", "a/:id"] {
        let add = |adapter: &mut AxumAdapter| {
            adapter.add_route(path, Method::GET, gateway());
        };
        let error = app_with::<Mixed>(add).await.err();
        let error = error.unwrap_or_else(|| panic!("{path:?} was accepted"));
        assert!(
            matches!(&error, AppError::InvalidRoute { path: found, .. } if found == path),
            "{path:?}: {error}"
        );
    }
    let add = |adapter: &mut AxumAdapter| {
        adapter.add_route("/lit/{x}", Method::GET, gateway());
    };
    let router = app_with::<Mixed>(add)
        .await
        .unwrap()
        .get_http_service()
        .unwrap();
    let (status, _, _) = send(&router, "GET", "/lit/5").await;
    assert_eq!(status, 404);
}

/// Unusual paths of the application's own routes end in `init` with a result, never in a panic of Axum.
#[tokio::test]
async fn unusual_paths_do_not_panic() {
    macro_rules! survives {
        ($($path:literal),*) => {$({
            route_list!(Odd, &[("GET", $path)]);
            let _ = app::<Odd>().await;
        })*};
    }
    survives!(
        "{", "}", "a/{", "{x}", "a/{*x}", "a:b", "*", ":", "a//b", "/", "/a/", "a/*/b", ":a/:a",
        "a/:/b", "{{", "a/*x/", "%", "a b", "é"
    );
}

/// Layers cover routes and the fallback, and their extensions reach the handler.
#[tokio::test]
async fn layers() {
    pravel_core::__private::mark_started();
    let mut app = Factory::create_with_adapter::<RouteModule<Mixed>, _>(AxumAdapter::new())
        .await
        .unwrap();
    app.get_http_adapter_mut().unwrap().map_router(|router| {
        router.layer(axum::middleware::map_request(
            |mut request: Request| async move {
                request.extensions_mut().insert(7_u8);
                request
            },
        ))
    });
    app.init().await.unwrap();
    assert!(app.get_http_adapter_mut().is_none());
    let router = app.get_http_service().unwrap();
    let (_, _, body) = send(&router, "GET", "/a/me").await;
    assert_eq!(body, "a/me None Some(7)");
}

/// The router of `build` takes further routes and layers of the caller.
#[tokio::test]
async fn the_router_can_be_extended() {
    let router = app::<Mixed>().await.unwrap().get_http_service().unwrap();
    let router = router
        .route("/more", axum::routing::get(|| async { "more" }))
        .layer(axum::middleware::map_request(
            |mut request: Request| async move {
                request.extensions_mut().insert(7_u8);
                request
            },
        ));
    let (status, _, body) = send(&router, "GET", "/more").await;
    assert_eq!((status, body.as_str()), (200, "more"));
    let (_, _, body) = send(&router, "GET", "/a/me").await;
    assert_eq!(body, "a/me None Some(7)");
    let (status, _, _) = send(&router, "GET", "/missing").await;
    assert_eq!(status, 404);
}

/// Layer that counts how often it is applied to a service.
#[derive(Clone, Default)]
struct Applied(Arc<AtomicUsize>);

impl<S> tower::Layer<S> for Applied {
    type Service = S;

    /// Counts the call and returns the service as it is.
    fn layer(&self, service: S) -> S {
        self.0.fetch_add(1, Ordering::Relaxed);
        service
    }
}

impl Applied {
    /// Sends two requests to each path, and asserts that the layer was applied at startup and not again.
    async fn assert_only_at_startup(&self, router: &Router, paths: &[&str]) {
        let at_startup = self.0.load(Ordering::Relaxed);
        assert!(at_startup > 0);
        for path in paths.iter().chain(paths) {
            send(router, "GET", path).await;
        }
        assert_eq!(self.0.load(Ordering::Relaxed), at_startup);
    }
}

/// A layer added with `map_router` is applied when the application starts, not for each request.
#[tokio::test]
async fn a_router_layer_is_applied_once() {
    let applied = Applied::default();
    let layer = applied.clone();
    let app = app_with::<Mixed>(|adapter| {
        adapter.map_router(|router| router.layer(layer));
    });
    let router = app.await.unwrap().get_http_service().unwrap();
    applied
        .assert_only_at_startup(&router, &["/a/me", "/missing"])
        .await;
}

/// A layer of a route given to `add_route` is applied when the application starts, not for each request.
#[tokio::test]
async fn a_layer_of_an_added_route_is_applied_once() {
    let applied = Applied::default();
    let route = gateway().layer(applied.clone());
    let app = app_with::<Mixed>(|adapter| {
        adapter.add_route("/ws", Method::GET, route);
    });
    let router = app.await.unwrap().get_http_service().unwrap();
    applied.assert_only_at_startup(&router, &["/ws"]).await;
}

/// A request without a body reads as empty, and its stream is still handed out once; a body is kept.
#[tokio::test]
async fn requests_with_and_without_a_body() {
    for text in ["", "abc"] {
        let converted = async || {
            let request = Request::new(Body::from(text));
            convert(request, &[], 16).await.0
        };
        let host = converted().await;
        let request = host.switch_to_http().unwrap().get_request();
        assert_eq!(request.bytes().await.unwrap(), text);
        assert!(request.take_body().is_none());
        let host = converted().await;
        let request = host.switch_to_http().unwrap().get_request();
        let stream = request.take_body().unwrap();
        assert!(request.take_body().is_none());
        assert_eq!(stream.collect().await.unwrap().to_bytes(), text);
    }
}

/// Sends a raw GET request over TCP and returns the whole answer.
async fn get(address: std::net::SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

/// Starts an application on a free port, starts a request of `delay` milliseconds, then shuts down.
/// Returns the answer, the recorded events and how long shutdown took.
async fn shut_down_during(
    delay: u64,
    timeout: Duration,
) -> (Option<String>, Vec<&'static str>, Duration) {
    let mut app = app::<Mixed>().await.unwrap();
    app.set_shutdown_timeout(Some(timeout));
    let events: Arc<Mutex<Vec<&'static str>>> = app.get();
    let handle = app.shutdown_handle();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(app.listen(listener));
    let request = tokio::spawn(async move { get(address, &format!("/slow/{delay}")).await });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let start = tokio::time::Instant::now();
    handle.shutdown();
    server.await.unwrap().unwrap();
    let elapsed = start.elapsed();
    let events = events.lock().unwrap().clone();
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
    let answer = match request.is_finished() || events.contains(&"handled") {
        true => Some(request.await.unwrap()),
        false => None,
    };
    (answer, events, elapsed)
}

/// Shutdown waits for a running request before the last phase.
#[tokio::test]
async fn graceful_shutdown() {
    let (answer, events, _) = shut_down_during(400, Duration::from_secs(5)).await;
    assert!(answer.unwrap().starts_with("HTTP/1.1 200 OK"));
    assert_eq!(events, ["destroy", "handled", "shutdown"]);
}

/// A shutdown timeout that cannot be added to the clock waits without a limit, and does not panic.
#[tokio::test]
async fn a_huge_shutdown_timeout_is_no_limit() {
    let (answer, events, _) = shut_down_during(200, Duration::MAX).await;
    assert!(answer.unwrap().starts_with("HTTP/1.1 200 OK"));
    assert_eq!(events, ["destroy", "handled", "shutdown"]);
}

/// Shutdown stops waiting at the deadline and still runs the last phase.
#[tokio::test]
async fn shutdown_deadline() {
    let (answer, events, elapsed) = shut_down_during(5_000, Duration::from_millis(100)).await;
    assert_eq!(answer, None);
    assert_eq!(events, ["destroy", "shutdown"]);
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
}

/// The address of the client reaches handlers, and the header timeout of the application reaches the server.
#[tokio::test]
async fn the_application_sets_the_server_options() {
    let mut app = app::<Mixed>().await.unwrap();
    app.set_header_read_timeout(Some(Duration::from_millis(100)));
    let handle = app.shutdown_handle();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(app.listen(listener));

    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let local = stream.local_addr().unwrap();
    let request = "GET /peer HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    assert!(answer.ends_with(&format!("Some({local})")), "{answer}");

    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET /peer HTTP/1.1\r\nhost: x\r\n")
        .await
        .unwrap();
    let mut rest = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(1), stream.read_to_end(&mut rest));
    assert!(read.await.is_ok());
    handle.shutdown();
    server.await.unwrap().unwrap();
}

/// An application can be shared between tasks: `Arc<App<..>>` is `Send`.
#[test]
fn the_application_is_sync() {
    /// Compiles only for `Sync` types.
    fn sync<T: Sync + Send>() {}
    sync::<App<RouteModule<Mixed>, AxumAdapter>>();
}

/// CL-4: a limit of 0 connections fails `listen` before `init` starts, so before any startup hook, and before the
/// address is bound: an address that is already taken still reports the limit.
#[tokio::test]
async fn a_limit_of_no_connections_fails_listen() {
    pravel_core::__private::mark_started();
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = taken.local_addr().unwrap();
    let mut app = Factory::create_with_adapter::<RouteModule<Mixed>, _>(AxumAdapter::new())
        .await
        .unwrap();
    app.set_max_connections(Some(0));
    let initialized = Arc::new(Mutex::new(false));
    let seen = initialized.clone();
    app.on_routes(move |_| {
        *seen.lock().unwrap() = true;
        Ok(())
    });
    let error = app.listen(address).await.unwrap_err();
    assert!(matches!(error, AppError::Listen { .. }), "{error}");
    let text = error.to_string();
    assert!(text.contains("limit on connections"), "{text}");
    assert!(!*initialized.lock().unwrap());
}

/// SM4-d: without the feature `tls`, `listen` with HTTPS set fails with the text of SM-R10, and nothing is bound.
#[cfg(not(feature = "tls"))]
#[tokio::test]
async fn sm4_d_https_needs_the_feature() {
    let mut app = app::<Mixed>().await.unwrap();
    app.set_https_options(HttpsOptions::from_pem("cert", "key"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let error = app.listen(listener).await.unwrap_err();
    assert!(matches!(error, AppError::Listen { .. }), "{error}");
    let text = error.to_string();
    assert!(
        text.ends_with("HTTPS needs the `tls` feature of pravel-platform-axum"),
        "{text}"
    );
}

/// SM4-d: with the feature, an unusable certificate fails `listen` with `AppError::Listen` before the address is
/// bound: an address that is already taken still reports the PEM.
#[cfg(feature = "tls")]
#[tokio::test]
async fn sm4_d_invalid_pem_fails_before_binding() {
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = taken.local_addr().unwrap();
    let mut app = app::<Mixed>().await.unwrap();
    app.set_https_options(HttpsOptions::from_pem("not pem", "not pem"));
    let error = app.listen(address).await.unwrap_err();
    assert!(matches!(error, AppError::Listen { .. }), "{error}");
    assert!(
        error.to_string().contains("invalid HTTPS certificate"),
        "{error}"
    );
}

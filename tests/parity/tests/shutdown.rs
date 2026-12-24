//! Shutdown of a listening application, client disconnects and signals: rules L3, L5, L8 and D1 to D4.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/nest-application.ts` (`dispose` closes the server
//! between `beforeApplicationShutdown` and `onApplicationShutdown`),
//! `packages/core/nest-application-context.ts` (`listenToShutdownSignals`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    io::{BufRead, BufReader, Read},
    net::SocketAddr,
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use pravel::{Route, ShutdownHandle, prelude::*};
use pravel_parity::*;
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

/// Application serving in a task.
struct Server {
    address: SocketAddr,
    handle: ShutdownHandle,
    task: JoinHandle<Result<(), AppError>>,
}

impl Server {
    /// Waits until `listen` returns and checks that it succeeded.
    async fn finished(self) {
        within("listen returns", self.task).await.unwrap().unwrap();
    }

    /// Waits until new connections are refused, which means that draining has begun.
    async fn stopped_accepting(&self) {
        let refused = async { while TcpStream::connect(self.address).await.is_ok() {} };
        within("connections are refused", refused).await;
    }
}

/// Declares `GET /slow`, which records its start, waits at `gate` and records its end.
fn slow_route(log: &Log, gate: &Gate) -> Route<TestController> {
    let (events, gate) = (log.clone(), gate.clone());
    RouteBuilder::get("slow").handler(move |_: Arc<TestController>| {
        let (events, gate) = (events.clone(), gate.clone());
        async move {
            events.push("handler start");
            gate.pass().await;
            events.push("handler end");
            Ok::<_, Exception>("done")
        }
    })
}

/// Serves the slow route behind an interceptor recording `I`, and `GET /ping`, which answers at once without
/// recording anything. `provider` is registered with its hooks. Returns once the server answers.
async fn serve(log: &Log, gate: &Gate, timeout: Option<Duration>, provider: Provider) -> Server {
    let events = log.clone();
    let recording = interceptor(move |ctx, next| {
        let is_slow = ctx
            .switch_to_http()
            .is_ok_and(|http| http.get_request().uri().path() == "/slow");
        let events = is_slow.then(|| events.clone());
        Box::pin(async move {
            let record = |event| events.iter().for_each(|events| events.push(event));
            record("I before");
            let result = next.handle().await;
            record("I after");
            result
        })
    });
    let ping = RouteBuilder::get("ping")
        .handler(|_: Arc<TestController>| async { Ok::<_, Exception>("pong") });
    let routes = ControllerBuilder::new("")
        .use_interceptors(recording)
        .route(slow_route(log, gate))
        .route(ping);
    let server = listen(routes, timeout, provider).await;
    // A stop request that arrives before `listen` serves ends it without binding (rule L8.1).
    let (status, _) = within("first answer", get_over_tcp(server.address, "/ping")).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    server
}

/// Serves the given routes on a free port.
async fn listen(
    routes: ControllerBuilder<TestController>,
    timeout: Option<Duration>,
    provider: Provider,
) -> Server {
    let mut content = Some((routes, provider));
    let setup = Setup::new(move |_, module| {
        if let Some((routes, provider)) = content.take() {
            module.controller(&Arc::new(TestController), routes);
            provider.register(module);
        }
    });
    let mut app = create::<Node<'R'>>(setup).await.unwrap();
    app.set_shutdown_timeout(timeout);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    Server {
        address: listener.local_addr().unwrap(),
        handle: app.shutdown_handle(),
        task: tokio::spawn(app.listen(listener)),
    }
}

/// L3: shutdown lets a running request finish, and `on_application_shutdown` runs only after it.
#[tokio::test]
async fn l3_a_waits_for_running_request() {
    let (log, gate) = (Log::new(), Gate::default());
    let server = serve(&log, &gate, None, Provider::new("P", &log)).await;
    let request = tokio::spawn(get_over_tcp(server.address, "/slow"));
    gate.reached(1).await;
    log.take();

    server.handle.shutdown();
    server.stopped_accepting().await;
    let before = ["P on_module_destroy", "P before_application_shutdown"];
    assert_eq!(log.take(), before);
    gate.open(1);
    let (status, _) = within("answer", request).await.unwrap();
    assert_eq!(status, "HTTP/1.1 200 OK");
    server.finished().await;
    assert_eq!(
        log.events(),
        ["handler end", "I after", "P on_application_shutdown"]
    );
}

/// L3: shutdown stops waiting at the deadline and still runs `on_application_shutdown`.
/// Known difference: NestJS has no deadline.
#[tokio::test]
async fn l3_b_deadline() {
    let (log, gate) = (Log::new(), Gate::default());
    let timeout = Duration::from_millis(100);
    let server = serve(&log, &gate, Some(timeout), Provider::new("P", &log)).await;
    let _connection = connect(server.address, "/slow").await;
    gate.reached(1).await;
    log.take();

    let start = Instant::now();
    server.handle.shutdown();
    server.finished().await;
    let elapsed = start.elapsed();
    assert!(elapsed >= timeout, "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    let expected = [
        "P on_module_destroy",
        "P before_application_shutdown",
        "P on_application_shutdown",
    ];
    assert_eq!(log.events(), expected);
}

/// L3: a new connection is still served while `before_application_shutdown` runs.
#[tokio::test]
async fn l3_c_serves_during_before_shutdown() {
    let (log, gate, hook) = (Log::new(), Gate::default(), Gate::default());
    let provider = Provider::new("P", &log).gate("before_application_shutdown", &hook);
    let server = serve(&log, &gate, None, provider).await;
    server.handle.shutdown();
    hook.reached(1).await;
    let (status, _) = within("answer", get_over_tcp(server.address, "/ping")).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    hook.open(1);
    server.finished().await;
}

/// L3: a client that disconnects during a request does not disturb shutdown: it completes without a deadline
/// and every hook runs once. Whether the handler itself continues is the subject of D1-a.
#[tokio::test]
async fn l3_d_client_disconnects() {
    let (log, gate) = (Log::new(), Gate::default());
    let server = serve(&log, &gate, None, Provider::new("P", &log)).await;
    let connection = connect(server.address, "/slow").await;
    gate.reached(1).await;
    disconnect(connection).await;
    gate.open(1);
    log.take();

    server.handle.shutdown();
    server.finished().await;
    let mut events = log.take();
    events.retain(|event| !["handler end", "I after"].contains(&event.as_str()));
    let expected = [
        "P on_module_destroy",
        "P before_application_shutdown",
        "P on_application_shutdown",
    ];
    assert_eq!(events, expected);
}

/// Ends a connection while its request is running, and waits until the server has noticed: after the end of
/// the client's data, the server closes its side without an answer.
async fn disconnect(mut connection: TcpStream) {
    connection.shutdown().await.unwrap();
    let mut answer = Vec::new();
    let end = connection.read_to_end(&mut answer);
    within("server closes the connection", end).await.unwrap();
    assert_eq!(answer, b"", "the request was answered");
}

/// D1: when the client disconnects, the handler and the interceptor's "after" part still run.
/// NestJS cannot cancel the handler's promise either.
#[tokio::test]
async fn d1_a_handler_survives_disconnect() {
    let (log, gate) = (Log::new(), Gate::default());
    let provider = Provider::new("P", &Log::new());
    let server = serve(&log, &gate, None, provider).await;
    let connection = connect(server.address, "/slow").await;
    gate.reached(1).await;
    disconnect(connection).await;
    gate.open(1);
    server.handle.shutdown();
    server.finished().await;
    let events = log.events();
    let expected = ["I before", "handler start", "handler end", "I after"];
    assert_eq!(events, expected);
}

/// D2: shutdown waits for a handler whose client is gone.
#[tokio::test]
async fn d1_b_shutdown_waits_for_abandoned_handler() {
    let (log, gate) = (Log::new(), Gate::default());
    let server = serve(&log, &gate, None, Provider::new("P", &log)).await;
    let connection = connect(server.address, "/slow").await;
    gate.reached(1).await;
    disconnect(connection).await;
    log.take();

    server.handle.shutdown();
    server.stopped_accepting().await;
    gate.open(1);
    server.finished().await;
    let expected = [
        "P on_module_destroy",
        "P before_application_shutdown",
        "handler end",
        "I after",
        "P on_application_shutdown",
    ];
    assert_eq!(log.events(), expected);
}

/// D2: the shutdown timeout also limits the wait for a handler whose client is gone.
#[tokio::test]
async fn d1_c_deadline_for_abandoned_handler() {
    let (log, gate) = (Log::new(), Gate::default());
    let timeout = Duration::from_millis(100);
    let server = serve(&log, &gate, Some(timeout), Provider::new("P", &log)).await;
    let connection = connect(server.address, "/slow").await;
    gate.reached(1).await;
    disconnect(connection).await;

    let start = Instant::now();
    server.handle.shutdown();
    server.finished().await;
    let elapsed = start.elapsed();
    assert!(elapsed >= timeout, "did not wait: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
}

/// Stands for a handler with a bug.
fn broken() -> Result<()> {
    panic!("expected panic of the test")
}

/// D3: a panic in a handler is answered with the default 500 body, and the server keeps serving.
#[tokio::test]
async fn d1_d_panic() {
    let panicking = RouteBuilder::get("panic").handler(|_: Arc<TestController>| async { broken() });
    let log = Log::new();
    let ping = RouteBuilder::get("ping").handler(log.handler());
    let routes = ControllerBuilder::new("").route(panicking).route(ping);
    let server = listen(routes, None, Provider::new("P", &log)).await;
    let (status, rest) = within("answer", get_over_tcp(server.address, "/panic")).await;
    let (next, _) = within("answer", get_over_tcp(server.address, "/ping")).await;
    assert_eq!(next, "HTTP/1.1 200 OK");
    assert_eq!(status, "HTTP/1.1 500 Internal Server Error");
    let (_, body) = rest.split_once("\r\n\r\n").unwrap();
    let body: Value = serde_json::from_str(body).unwrap();
    let expected = json!({ "statusCode": 500, "message": "Internal server error" });
    assert_eq!(body, expected);
}

/// D4: an in-process call runs in the caller's task, so dropping it cancels the handler.
#[tokio::test]
async fn d1_e_dropped_in_process_call() {
    let (log, gate) = (Log::new(), Gate::default());
    let router = router(ControllerBuilder::new("").route(slow_route(&log, &gate))).await;
    {
        let mut request = std::pin::pin!(send(&router, call("GET", "/slow").build()));
        assert!(poll_once(request.as_mut()).await.is_none());
    }
    gate.reached(1).await;
    gate.open(1);
    tokio::task::yield_now().await;
    assert_eq!(log.events(), ["handler start"]);
}

/// Starts `listen` with one provider whose `on_module_init` waits at a gate. Returns once the hook runs.
async fn listen_in_init(log: &Log, provider: Provider, timeout: Duration) -> (Server, Gate) {
    let gate = Gate::default();
    let provider = provider.gate("on_module_init", &gate);
    let server = listen(ControllerBuilder::new(""), Some(timeout), provider).await;
    gate.reached(1).await;
    assert_eq!(log.take(), ["P on_module_init"]);
    (server, gate)
}

/// Shutdown hooks of the provider P, without a signal.
const P_SHUTDOWN: [&str; 3] = [
    "P on_module_destroy",
    "P before_application_shutdown",
    "P on_application_shutdown",
];

/// L8.1: a stop request during an init hook that never ends is obeyed after the shutdown timeout.
#[tokio::test]
async fn l7_c_stop_during_endless_init_hook() {
    let log = Log::new();
    let timeout = Duration::from_millis(100);
    let (server, _gate) = listen_in_init(&log, Provider::new("P", &log), timeout).await;
    server.handle.shutdown();
    // Shorter than `within`: the shutdown timeout is 100 ms.
    let result = tokio::time::timeout(Duration::from_secs(1), server.task).await;
    let result = result.expect("`listen` did not return after the shutdown timeout");
    result.unwrap().unwrap();
    assert_eq!(log.events(), P_SHUTDOWN);
}

/// L8.1: when the init hook running at the time of a stop request fails, `listen` returns its error, and the
/// shutdown hooks run.
#[tokio::test]
async fn l7_e_stop_during_failing_init_hook() {
    let log = Log::new();
    let provider = Provider::new("P", &log).failing("P on_module_init");
    let (server, gate) = listen_in_init(&log, provider, Duration::from_secs(10)).await;
    server.handle.shutdown();
    gate.open(1);
    let error = within("listen returns", server.task).await.unwrap();
    assert!(
        matches!(
            &error,
            Err(AppError::Hook {
                hook: "on_module_init",
                ..
            })
        ),
        "{error:?}"
    );
    assert_eq!(log.events(), P_SHUTDOWN);
}

/// L8.1: a stop request made before `listen` starts is obeyed: no init hook runs, the port is not bound, the
/// shutdown hooks run and the result is `Ok`. The test holds the port, so binding it would fail.
#[tokio::test]
async fn l7_g_stop_before_listen() {
    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |_, module| Provider::new("P", &events).register(module));
    let app = create::<Node<'R'>>(setup).await.unwrap();
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.shutdown_handle().shutdown();
    let listening = app.listen(port.local_addr().unwrap());
    within("listen returns", listening).await.unwrap();
    assert_eq!(log.events(), P_SHUTDOWN);
}

/// Child process running `signal_app`.
#[cfg(unix)]
struct ChildApp {
    child: Child,
    output: BufReader<ChildStdout>,
}

#[cfg(unix)]
impl ChildApp {
    /// Starts the program and returns it with the first line it prints.
    fn start(arguments: &[&str]) -> (Self, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_signal_app"))
            .args(arguments)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        (Self { child, output }, line.trim().to_owned())
    }

    /// Sends a signal, such as `TERM`, and waits for the end. Returns the exit status and the lines printed
    /// since the first one.
    async fn stop(mut self, signal: &str) -> (ExitStatus, Vec<String>) {
        let kill = Command::new("kill")
            .args(["-s", signal, &self.child.id().to_string()])
            .status();
        assert!(kill.unwrap().success());
        let exit = tokio::task::spawn_blocking(move || {
            let mut rest = String::new();
            self.output.read_to_string(&mut rest).unwrap();
            (self.child.wait().unwrap(), rest)
        });
        let (status, rest) = within("child exits", exit).await.unwrap();
        (status, rest.lines().map(str::to_owned).collect())
    }
}

/// Runs a serving child, waits until it answers and sends it a signal.
#[cfg(unix)]
async fn stop_serving(mode: &str, signal: &str) -> (ExitStatus, Vec<String>) {
    let (child, address) = ChildApp::start(&[mode]);
    // The application installs its signal handlers before it accepts, so an answer proves they are in place.
    let ping = get_over_tcp(address.parse().unwrap(), "/ping");
    let (status, _) = within("child answers", ping).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    child.stop(signal).await
}

/// Runs a child that receives SIGTERM during its first init hook. This process holds the child's port, so
/// that the child would fail if it tried to bind it.
#[cfg(target_os = "linux")]
async fn terminate_in_init(mode: &str) -> (ExitStatus, Vec<String>) {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = port.local_addr().unwrap().to_string();
    let (child, line) = ChildApp::start(&[mode, &address]);
    assert_eq!(line, "waiting");
    child.stop("TERM").await
}

/// L7-a: with `enable_shutdown_hooks`, SIGTERM leads to a graceful shutdown with exit code 0, and the hooks
/// that take a signal receive it. Known difference: NestJS re-raises the signal, unless `useProcessExit` is set.
#[cfg(unix)]
#[tokio::test]
async fn l7_a_sigterm() {
    let (status, output) = stop_serving("serve", "TERM").await;
    assert_eq!(status.code(), Some(0), "{status}");
    let expected = [
        "R create",
        "R on_module_init",
        "R on_application_bootstrap",
        "handler",
        "R on_module_destroy",
        "R before_application_shutdown Sigterm",
        "R on_application_shutdown Sigterm",
        "R drop",
    ];
    assert_eq!(output, expected);
}

/// L8: SIGINT (Ctrl+C) shuts down like SIGTERM, and the hooks receive `Sigint`.
#[cfg(unix)]
#[tokio::test]
async fn l7_j_sigint() {
    let (status, output) = stop_serving("serve", "INT").await;
    assert_eq!(status.code(), Some(0), "{status}");
    let expected = [
        "R create",
        "R on_module_init",
        "R on_application_bootstrap",
        "handler",
        "R on_module_destroy",
        "R before_application_shutdown Sigint",
        "R on_application_shutdown Sigint",
        "R drop",
    ];
    assert_eq!(output, expected);
}

/// Events of the shutdown of the child's provider and module after SIGTERM.
#[cfg(target_os = "linux")]
const CHILD_SHUTDOWN: [&str; 7] = [
    "P on_module_destroy",
    "R on_module_destroy",
    "P before_application_shutdown Sigterm",
    "R before_application_shutdown Sigterm",
    "P on_application_shutdown Sigterm",
    "R on_application_shutdown Sigterm",
    "R drop",
];

/// L8 and L8.1: after SIGTERM during an init hook of `listen`, that hook finishes, the other init and
/// bootstrap hooks are skipped, the port is not bound and the shutdown hooks receive the signal.
/// Linux only, because the child reads its signal handlers from `/proc`.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn l7_b_sigterm_during_listen_init() {
    let (status, output) = terminate_in_init("listen").await;
    assert_eq!(status.code(), Some(0), "{status}; {output:?}");
    let init = ["R create", "W started", "W finished"];
    assert_eq!(output, [&init[..], &CHILD_SHUTDOWN].concat());
}

/// L8.1: when the init hook running at the time of SIGTERM fails, its error is returned, and the shutdown
/// hooks still receive the signal.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn l7_h_sigterm_during_failing_init_hook() {
    let (status, output) = terminate_in_init("listen-failing").await;
    assert_eq!(status.code(), Some(1), "{status}; {output:?}");
    let start = ["R create", "W started", "W failed"];
    let error = ["`on_module_init` failed in module `Node<'R'>`: W failed"];
    assert_eq!(output, [&start[..], &CHILD_SHUTDOWN, &error].concat());
}

/// L8.2: SIGTERM during a direct `init` does not interrupt it; the following `listen` shuts down unbound.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn l7_d_sigterm_during_direct_init() {
    let (status, output) = terminate_in_init("init").await;
    assert_eq!(status.code(), Some(0), "{status}; {output:?}");
    let init = [
        "R create",
        "W started",
        "W finished",
        "P on_module_init",
        "R on_module_init",
        "P on_application_bootstrap",
        "R on_application_bootstrap",
    ];
    assert_eq!(output, [&init[..], &CHILD_SHUTDOWN].concat());
}

/// L5 and L8.2: SIGTERM during a direct `init` that then fails is kept. The following `listen` returns
/// `InitFailed`, and its shutdown hooks receive the signal.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn l7_i_sigterm_during_failing_direct_init() {
    let (status, output) = terminate_in_init("init-failing").await;
    assert_eq!(status.code(), Some(1), "{status}; {output:?}");
    let start = ["R create", "W started", "W failed"].map(str::to_owned);
    let init_error = "`on_module_init` failed in module `Node<'R'>`: W failed".to_owned();
    let mut expected = start.to_vec();
    expected.push(init_error);
    expected.extend(CHILD_SHUTDOWN.map(str::to_owned));
    expected.push(AppError::InitFailed.to_string());
    assert_eq!(output, expected);
}

/// L7: without `enable_shutdown_hooks`, SIGTERM ends the process at once and no hook runs.
/// NestJS only subscribes to signals in `enableShutdownHooks` of `nest-application-context.ts`.
#[cfg(unix)]
#[tokio::test]
async fn l7_f_sigterm_without_hooks() {
    use std::os::unix::process::ExitStatusExt;
    let (status, output) = stop_serving("serve-no-hooks", "TERM").await;
    assert_eq!(status.signal(), Some(15), "{status}");
    assert_eq!(output.len(), 0, "{output:?}");
}

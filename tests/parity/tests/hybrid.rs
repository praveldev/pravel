//! Applications that serve messages: rules HY1 to HY4 and HY6, over the real Axum adapter and TCP.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/nest-application.ts` (`connectMicroservice`,
//! `startAllMicroservices`, and `inheritAppConfig`, which copies the global guards, interceptors, pipes and filters
//! of the application), `packages/core/nest-application-context.ts` (shutdown order), and
//! `packages/microservices/nest-microservice.ts`. The effect of `inheritAppConfig` on an `APP_GUARD` that rejects
//! was observed on a running NestJS 12.7.4 service on 2026-12-22.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    io::{BufRead, BufReader, Read},
    net::SocketAddr,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use pravel::{AppError, prelude::*};
use pravel_parity::*;
use serde_json::{Value as Json, json};
use tokio::net::{TcpListener, TcpStream};

/// A controller named `x` with the given routes.
fn controller() -> ControllerBuilder<TestController> {
    ControllerBuilder::new("x")
}

/// A module with the routes of the controller `x`, and a provider `P` whose hooks are recorded in `log`.
fn module_with(routes: ControllerBuilder<TestController>, log: &Log) -> Setup {
    let (mut routes, hooks) = (Some(routes), log.clone());
    Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes);
        }
        Provider::new("P", &hooks).register(module);
    })
}

/// The five hooks of the provider `P`, in the order of a whole life.
const P_LIFE: [&str; 5] = [
    "P on_module_init",
    "P on_application_bootstrap",
    "P on_module_destroy",
    "P before_application_shutdown",
    "P on_application_shutdown",
];

/// Routes `h` for HTTP and for messages, answering `"ok"`.
fn both(log: &Log) -> ControllerBuilder<TestController> {
    controller()
        .route(RouteBuilder::get("h").handler(log.handler()))
        .route(message_pattern("h").handler(log.handler()))
}

/// HY1-a: a hybrid application serves HTTP and messages at once, and its provider lives once: each hook ran once.
#[tokio::test]
async fn hy1_a_http_and_messages() {
    let log = Log::new();
    let hybrid = start_hybrid::<Node<'R'>>(module_with(both(&Log::new()), &log), |app, server| {
        app.connect_microservice(server);
    })
    .await;
    assert_eq!(hybrid.get("/x/h").await, (200, "ok".to_owned()));
    assert_eq!(
        hybrid.ask(json!("h"), Json::Null).await,
        response(json!("ok"))
    );
    hybrid.stop().await.unwrap();
    assert_eq!(log.events(), P_LIFE);
}

/// Binds a listener and returns it with its port.
async fn bound() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// Lines of the log that tell a server started to listen.
fn listening(logs: &Log) -> Vec<String> {
    let all = logs.events();
    all.into_iter()
        .filter(|line| line.contains("listening"))
        .collect()
}

/// HY1-c: when the second of two connected servers cannot bind, `listen` returns the `Io` error, the first server
/// has stopped, every hook ran once, and the HTTP port was never opened.
#[tokio::test]
async fn hy1_c_second_server_cannot_bind() {
    let logs = Log::new();
    let _recorder = Recorder::install(&logs);
    let hooks = Log::new();
    let setup = module_with(
        controller().route(message_pattern("h").handler(hooks.handler())),
        &hooks,
    );
    let (first, first_port) = bound().await;
    let (_taken, taken_port) = bound().await;
    let mut app = create_with(setup, Factory::create::<Node<'R'>>())
        .await
        .unwrap();
    app.connect_microservice(TcpServer::from_listener(first))
        .connect_microservice(TcpServer::new("127.0.0.1", taken_port));
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let result = within("listen returns", app.listen(address)).await;
    assert!(matches!(result, Err(AppError::Listen { .. })), "{result:?}");
    assert_eq!(hooks.events(), P_LIFE);
    let first_server = format!("INFO microservice listening on tcp://127.0.0.1:{first_port}");
    assert_eq!(
        listening(&logs),
        [first_server],
        "no line `listening on` of HTTP"
    );
    assert!(
        TcpStream::connect(("127.0.0.1", first_port)).await.is_err(),
        "the first server stopped"
    );
}

/// HY1-d: `serve_connected` serves every connected server and opens no HTTP port.
#[tokio::test]
async fn hy1_d_serve_connected() {
    let logs = Log::new();
    let _recorder = Recorder::install(&logs);
    let (first, second) = (bound().await.0, bound().await.0);
    let addresses = [first.local_addr().unwrap(), second.local_addr().unwrap()];
    let log = Log::new();
    let mut app = create_with(
        module_with(both(&Log::new()), &log),
        Factory::create::<Node<'R'>>(),
    )
    .await
    .unwrap();
    app.connect_microservice(TcpServer::from_listener(first))
        .connect_microservice(TcpServer::from_listener(second));
    let handle = app.shutdown_handle();
    let serving = tokio::spawn(app.serve_connected());
    for address in addresses {
        let mut raw = Raw::connect(address).await;
        raw.send(&request(json!("h"), Json::Null)).await;
        assert_eq!(raw.read_packet().await, response(json!("ok")));
    }
    handle.shutdown();
    within("serve_connected returns", serving)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        listening(&logs).len(),
        2,
        "two servers, and no HTTP: {:?}",
        logs.events()
    );
    assert_eq!(log.events(), P_LIFE);
}

/// HY2: a message that arrives while `on_application_bootstrap` runs is not handled before the hook ends.
/// The test gives the application a hundred turns to handle it, instead of waiting for a time.
#[tokio::test]
async fn hy2_a_messages_wait_for_bootstrap() {
    let (log, gate) = (Log::new(), Gate::default());
    let events = log.clone();
    let setup = {
        let (log, gate) = (log.clone(), gate.clone());
        let mut routes = Some(controller().route(message_pattern("h").handler(events.handler())));
        Setup::new(move |_, module| {
            if let Some(routes) = routes.take() {
                module.controller(&Arc::new(TestController), routes);
            }
            Provider::new("P", &log)
                .gate("on_application_bootstrap", &gate)
                .register(module);
        })
    };
    let hybrid = start_hybrid::<Node<'R'>>(setup, |app, server| {
        app.connect_microservice(server);
    })
    .await;
    gate.reached(1).await;
    let mut raw = hybrid.raw().await;
    raw.send(&request(json!("h"), Json::Null)).await;
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        log.events(),
        ["P on_module_init", "P on_application_bootstrap"],
        "the handler did not run"
    );
    gate.open(1);
    assert_eq!(raw.read_packet().await, response(json!("ok")));
    assert_eq!(&log.events()[2..], ["handler"]);
    hybrid.stop().await.unwrap();
}

/// HY2-b: `init` finds an invalid handler before any hook runs and before any port is opened.
#[tokio::test]
async fn hy2_b_invalid_handler() {
    let logs = Log::new();
    let _recorder = Recorder::install(&logs);
    let hooks = Log::new();
    let routes = controller()
        .route(message_pattern("same").handler(hooks.handler()))
        .route(message_pattern("same").handler(hooks.handler()));
    let (server, _) = bound().await;
    let mut app = create_with(module_with(routes, &hooks), Factory::create::<Node<'R'>>())
        .await
        .unwrap();
    app.connect_microservice(TcpServer::from_listener(server));
    match within("init returns", app.init()).await {
        Err(AppError::InvalidHandler { reason, .. }) => {
            assert!(reason.contains("`same`"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(hooks.events(), [] as [&str; 0], "no hook ran");
    assert_eq!(listening(&logs), [] as [&str; 0], "no port was opened");
}

/// HY2-c: a microservice connected after `init` logs a warning and is not served.
#[tokio::test]
async fn hy2_c_connected_after_init() {
    let logs = Log::new();
    let _recorder = Recorder::install(&logs);
    let log = Log::new();
    let mut app = create_with(
        module_with(both(&log), &log),
        Factory::create::<Node<'R'>>(),
    )
    .await
    .unwrap();
    app.init().await.unwrap();
    let (late, late_port) = bound().await;
    app.connect_microservice(TcpServer::from_listener(late));
    let warnings: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|line| line.contains("`connect`"))
        .collect();
    assert_eq!(warnings.len(), 1, "{:?}", logs.events());
    assert!(warnings[0].starts_with("WARN"), "{warnings:?}");
    assert!(
        TcpStream::connect(("127.0.0.1", late_port)).await.is_err(),
        "the late server is not served"
    );
}

/// An `APP_GUARD` that rejects every call and records itself.
fn rejecting(log: &Log) -> impl CanActivate + use<> {
    let log = log.clone();
    guard(move |_| {
        log.push("APP_GUARD");
        Ok(false)
    })
}

/// A module whose `APP_GUARD` rejects, with the message `h`.
fn guarded(log: &Log) -> Setup {
    let (events, guard_log) = (log.clone(), log.clone());
    let mut routes = Some(controller().route(message_pattern("h").handler(events.handler())));
    Setup::new(move |_, module| {
        if let Some(routes) = routes.take() {
            module.controller(&Arc::new(TestController), routes);
        }
        module.app_guard(rejecting(&guard_log));
    })
}

/// HY3: a rejecting `APP_GUARD` of a hybrid application does not stop a message, as in NestJS 12.7.4 without
/// `inheritAppConfig`.
#[tokio::test]
async fn hy3_a_app_guard_does_not_reach_messages() {
    let log = Log::new();
    let hybrid = start_hybrid::<Node<'R'>>(guarded(&log), |app, server| {
        app.connect_microservice(server);
    })
    .await;
    assert_eq!(
        hybrid.ask(json!("h"), Json::Null).await,
        response(json!("ok"))
    );
    assert_eq!(log.events(), ["handler"]);
    hybrid.stop().await.unwrap();
}

/// HY3: with `inherit_app_config(true)` the same `APP_GUARD` rejects the message with "Forbidden resource", as in
/// NestJS 12.7.4.
#[tokio::test]
async fn hy3_a_app_guard_reaches_inheriting_messages() {
    let log = Log::new();
    let hybrid = start_hybrid::<Node<'R'>>(guarded(&log), |app, server| {
        app.connect_microservice(MicroserviceOptions::new(server).inherit_app_config(true));
    })
    .await;
    let answer = hybrid.ask(json!("h"), Json::Null).await;
    assert_eq!(
        answer,
        failure(json!({ "status": "error", "message": "Forbidden resource" }))
    );
    assert_eq!(log.events(), ["APP_GUARD"]);
    hybrid.stop().await.unwrap();
}

/// HY3-b: with inheritance a message passes the guard of the module (`APP_GUARD`), of the application and of the
/// options, in this order; an HTTP request passes the first two only.
#[tokio::test]
async fn hy3_b_inherited_components_in_order() {
    let log = Log::new();
    let setup = {
        let log = log.clone();
        let mut routes = Some(both(&log));
        Setup::new(move |_, module| {
            if let Some(routes) = routes.take() {
                module.controller(&Arc::new(TestController), routes);
            }
            module.app_guard(log.guard("APP_GUARD"));
        })
    };
    let options = log.clone();
    let global = log.clone();
    let hybrid = start_hybrid::<Node<'R'>>(setup, move |app, server| {
        app.use_global_guards(global.guard("application"));
        app.connect_microservice(
            MicroserviceOptions::new(server)
                .inherit_app_config(true)
                .use_global_guards(options.guard("options")),
        );
    })
    .await;
    assert_eq!(
        hybrid.ask(json!("h"), Json::Null).await,
        response(json!("ok"))
    );
    assert_eq!(
        log.take(),
        ["APP_GUARD", "application", "options", "handler"]
    );
    assert_eq!(hybrid.get("/x/h").await.0, 200);
    assert_eq!(log.take(), ["APP_GUARD", "application", "handler"]);
    hybrid.stop().await.unwrap();
}

/// HY3-c: the four kinds of components of the options, without inheritance, run for a message, global before
/// controller. The filter nearest to the handler answers alone.
#[tokio::test]
async fn hy3_c_components_of_the_options() {
    let log = Log::new();
    let events = log.clone();
    let failing = message_pattern("h").params((payload(),)).handler(
        move |_: Arc<TestController>, _: Value| {
            events.push("handler");
            async { Err::<(), Exception>(BadRequestException::new("no").into()) }
        },
    );
    let routes = controller()
        .use_guards(log.guard("C guard"))
        .use_interceptors(log.interceptor("C"))
        .use_pipes(log.pipe("C pipe"))
        .use_filters(log.filter::<Exception>("C filter"))
        .route(failing);
    let options = log.clone();
    let hybrid = start_hybrid::<Node<'R'>>(routes_setup(routes), move |app, server| {
        app.connect_microservice(
            MicroserviceOptions::new(server)
                .use_global_guards(options.guard("G guard"))
                .use_global_interceptors(options.interceptor("G"))
                .use_global_pipes(options.pipe("G pipe"))
                .use_global_filters(options.filter::<Exception>("G filter")),
        );
    })
    .await;
    assert_eq!(
        hybrid.ask(json!("h"), json!(1)).await,
        response(json!("C filter"))
    );
    let expected = [
        "G guard", "C guard", "G before", "C before", "G pipe", "C pipe", "handler", "C after",
        "G after", "C filter",
    ];
    assert_eq!(log.events(), expected);
    hybrid.stop().await.unwrap();
}

/// Routes `slow` for HTTP and for messages: each records its start and its end and waits at its own gate.
fn slow_routes(log: &Log, http: &Gate, messages: &Gate) -> ControllerBuilder<TestController> {
    let slow = |gate: &Gate, name: &'static str| {
        let (log, gate) = (log.clone(), gate.clone());
        move |_: Arc<TestController>| {
            let (log, gate) = (log.clone(), gate.clone());
            async move {
                log.push(format!("{name} start"));
                gate.pass().await;
                log.push(format!("{name} end"));
                Ok::<_, Exception>(name)
            }
        }
    };
    controller()
        .route(RouteBuilder::get("slow").handler(slow(http, "http")))
        .route(message_pattern("slow").handler(slow(messages, "message")))
}

/// HY4-b: a slow HTTP request and a slow message are both answered before `on_application_shutdown`, which runs
/// once.
#[tokio::test]
async fn hy4_b_both_drain_before_the_last_hook() {
    let (log, http, messages) = (Log::new(), Gate::default(), Gate::default());
    let setup = module_with(slow_routes(&log, &http, &messages), &log);
    let hybrid = start_hybrid::<Node<'R'>>(setup, |app, server| {
        app.connect_microservice(server);
    })
    .await;
    let get = tokio::spawn(http_get(hybrid.http, "/x/slow"));
    let mut raw = hybrid.raw().await;
    raw.send(&request(json!("slow"), Json::Null)).await;
    http.reached(1).await;
    messages.reached(1).await;
    hybrid.handle.shutdown();
    let refused = async {
        while TcpStream::connect(hybrid.http).await.is_ok()
            || TcpStream::connect(hybrid.messages).await.is_ok()
        {}
    };
    within("both servers stop accepting", refused).await;
    http.open(1);
    messages.open(1);
    assert_eq!(
        within("the request", get).await.unwrap(),
        (200, "http".to_owned())
    );
    assert_eq!(raw.read_packet().await, response(json!("message")));
    within("listen returns", hybrid.finished()).await.unwrap();
    let events = log.events();
    let position = |event: &str| events.iter().position(|line| line == event).unwrap();
    let last = position("P on_application_shutdown");
    assert!(
        position("http end") < last && position("message end") < last,
        "{events:?}"
    );
    assert!(
        position("P before_application_shutdown")
            < position("http end").min(position("message end"))
    );
    assert_eq!(
        events.iter().filter(|line| line.starts_with("P ")).count(),
        5,
        "{events:?}"
    );
}

/// HY4-c: handlers that run longer than a shutdown timeout of 100 ms, on both sides, make `listen` return after
/// about 100 ms: the two servers share one deadline instead of waiting 200 ms.
#[tokio::test]
async fn hy4_c_one_deadline_for_both_servers() {
    let (log, http, messages) = (Log::new(), Gate::default(), Gate::default());
    let hybrid = start_hybrid::<Node<'R'>>(
        routes_setup(slow_routes(&log, &http, &messages)),
        |app, server| {
            app.set_shutdown_timeout(Some(Duration::from_millis(100)));
            app.connect_microservice(server);
        },
    )
    .await;
    let _get = tokio::spawn(http_get(hybrid.http, "/x/slow"));
    let mut raw = hybrid.raw().await;
    raw.send(&request(json!("slow"), Json::Null)).await;
    http.reached(1).await;
    messages.reached(1).await;
    let began = Instant::now();
    hybrid.handle.shutdown();
    within("listen returns", hybrid.finished()).await.unwrap();
    let elapsed = began.elapsed();
    assert!(elapsed >= Duration::from_millis(100), "{elapsed:?}");
    assert!(
        elapsed < Duration::from_millis(190),
        "the two deadlines did not add up: {elapsed:?}"
    );
}

/// HY4-d: a message that arrives during `before_application_shutdown` is still answered, and so is an HTTP request.
#[tokio::test]
async fn hy4_d_accepting_during_before_application_shutdown() {
    let (log, gate) = (Log::new(), Gate::default());
    let setup = {
        let (log, gate) = (log.clone(), gate.clone());
        let mut routes = Some(both(&Log::new()));
        Setup::new(move |_, module| {
            if let Some(routes) = routes.take() {
                module.controller(&Arc::new(TestController), routes);
            }
            Provider::new("P", &log)
                .gate("before_application_shutdown", &gate)
                .register(module);
        })
    };
    let hybrid = start_hybrid::<Node<'R'>>(setup, |app, server| {
        app.connect_microservice(server);
    })
    .await;
    // An answer shows that the servers are running; a stop request before that would end `listen` while it starts.
    assert_eq!(
        hybrid.ask(json!("h"), Json::Null).await,
        response(json!("ok"))
    );
    hybrid.handle.shutdown();
    gate.reached(1).await;
    assert_eq!(
        hybrid.ask(json!("h"), Json::Null).await,
        response(json!("ok"))
    );
    assert_eq!(hybrid.get("/x/h").await, (200, "ok".to_owned()));
    gate.open(1);
    hybrid.finished().await.unwrap();
    let expected = [
        "P on_module_destroy",
        "P before_application_shutdown",
        "P on_application_shutdown",
    ];
    assert_eq!(&log.events()[2..], expected);
}

/// HY6-a: SIGTERM stops a standalone microservice with exit code 0, and its hooks receive the signal.
/// Known difference: NestJS re-raises the signal.
#[cfg(unix)]
#[tokio::test]
async fn hy6_a_sigterm_to_a_microservice() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_microservice_app"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let address: SocketAddr = line.trim().parse().unwrap();
    // The application installs its signal handlers before it accepts, so an answer proves they are in place.
    let mut raw = Raw::connect(address).await;
    raw.send(&request(json!("ping"), Json::Null)).await;
    assert_eq!(raw.read_packet().await, response(json!("ok")));
    let kill = Command::new("kill")
        .args(["-s", "TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    let exit = tokio::task::spawn_blocking(move || {
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        (child.wait().unwrap(), rest)
    });
    let (status, rest) = within("child exits", exit).await.unwrap();
    assert_eq!(status.code(), Some(0), "{status}");
    let lines: Vec<_> = rest.lines().collect();
    let expected = [
        "R create",
        "P on_module_init",
        "R on_module_init",
        "P on_application_bootstrap",
        "R on_application_bootstrap",
        "handler",
        "P on_module_destroy",
        "R on_module_destroy",
        "P before_application_shutdown Sigterm",
        "R before_application_shutdown Sigterm",
        "P on_application_shutdown Sigterm",
        "R on_application_shutdown Sigterm",
        "R drop",
    ];
    assert_eq!(lines, expected);
}

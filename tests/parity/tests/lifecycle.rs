//! Order and failure of the lifecycle hooks: rules L1, L2 and L4 to L7.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/nest-application-context.ts` for the phases and the
//! module order, `packages/core/injector/topology-tree/topology-tree.ts` for the longest import path,
//! `packages/core/hooks/*.ts` for the order within a module,
//! `integration/hooks/e2e/lifecycle-hook-order.spec.ts` for the order of the five hooks.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_parity::*;
use tokio::net::TcpListener;

/// Hooks that run during `init`, in phase order.
const INIT: [&str; 2] = ["on_module_init", "on_application_bootstrap"];

/// Hooks that run during `close`, in phase order.
const SHUTDOWN: [&str; 3] = [
    "on_module_destroy",
    "before_application_shutdown",
    "on_application_shutdown",
];

/// Root imports A and B; A imports C.
type Chain = Node<'R', (Arc<Node<'A', (Arc<Node<'C'>>,)>>, Arc<Node<'B'>>)>;

/// Root imports A and B.
type Flat = Node<'R', (Arc<Node<'A'>>, Arc<Node<'B'>>)>;

/// Setup recording hooks in `log`, without module content.
fn recording(log: &Log) -> Setup {
    Setup::new(|_, _| {}).hooks(log)
}

/// Creates an application and forgets the creation events.
async fn created<M: Module>(setup: Setup, log: &Log) -> App<M, AxumAdapter> {
    let app = create(setup).await.unwrap();
    log.take();
    app
}

/// Lists the events of phases that each run for all `names`, in order.
fn phases(names: &[&str], hooks: &[&str]) -> Vec<String> {
    let of_hook = |hook| names.iter().map(move |name| format!("{name} {hook}"));
    hooks.iter().flat_map(of_hook).collect()
}

/// L1: modules initialize from the farthest to the root, and init completes before bootstrap starts.
#[tokio::test]
async fn l1_a_init_order() {
    let log = Log::new();
    let mut app = created::<Chain>(recording(&log), &log).await;
    app.init().await.unwrap();
    assert_eq!(log.events(), phases(&["C", "A", "B", "R"], &INIT));
}

/// L1: the longest import path decides, so C runs before A although the root also imports C directly.
#[tokio::test]
async fn l1_b_longest_path() {
    type Root = Node<'R', (Arc<Node<'C'>>, Arc<Node<'A', (Arc<Node<'C'>>,)>>)>;
    let log = Log::new();
    let mut app = created::<Root>(recording(&log), &log).await;
    app.init().await.unwrap();
    assert_eq!(log.events(), phases(&["C", "A", "R"], &INIT));
}

/// Creates one module that registers itself first, then the providers P1 and P2.
async fn module_with_providers(log: &Log) -> App<Node<'M'>, AxumAdapter> {
    let events = log.clone();
    let setup = Setup::new(move |_, module| {
        Provider::new("P1", &events).register(module);
        Provider::new("P2", &events).register(module);
    });
    created(setup.hooks(log), log).await
}

/// L1.1: providers initialize in registration order and the module last, although it was registered first.
#[tokio::test]
async fn l1_c_module_after_providers() {
    let log = Log::new();
    let mut app = module_with_providers(&log).await;
    app.init().await.unwrap();
    assert_eq!(log.events(), phases(&["P1", "P2", "M"], &INIT));
}

/// Module that registers itself between its two providers.
struct Between(Log);

tokio::task_local! {
    /// Log of the [`Between`] module being created.
    static LOG: Log;
}

impl Module for Between {
    type Imports = ();

    /// Takes the log of the current test.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(LOG.get()))
    }

    /// Registers P1, the module itself, then P2.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        Provider::new("P1", &self.0).register(module);
        module.on_module_init(self).on_module_destroy(self);
        Provider::new("P2", &self.0).register(module);
    }
}

impl OnModuleInit for Between {
    /// Records the call.
    async fn on_module_init(&self) -> Result<()> {
        self.0.push("M on_module_init");
        Ok(())
    }
}

impl OnModuleDestroy for Between {
    /// Records the call.
    async fn on_module_destroy(&self) -> Result<()> {
        self.0.push("M on_module_destroy");
        Ok(())
    }
}

/// L1.1: a module registered between its providers still initializes last.
#[tokio::test]
async fn l1_d_module_registered_between_providers() {
    let log = Log::new();
    let app = LOG.scope(log.clone(), Factory::create::<Between>()).await;
    app.unwrap().init().await.unwrap();
    let mut expected = phases(&["P1", "P2", "M"], &INIT[..1]);
    expected.extend(phases(&["P1", "P2"], &INIT[1..]));
    assert_eq!(log.events(), expected);
}

/// L2: each shutdown phase completes for all modules before the next, in reverse init order.
#[tokio::test]
async fn l2_a_shutdown_order() {
    let log = Log::new();
    let mut app = created::<Chain>(recording(&log), &log).await;
    app.init().await.unwrap();
    log.take();
    app.close().await.unwrap();
    assert_eq!(log.events(), phases(&["R", "B", "A", "C"], &SHUTDOWN));
}

/// L2.1: providers shut down in reverse registration order, and the module itself still last.
#[tokio::test]
async fn l2_b_providers_in_reverse() {
    let log = Log::new();
    let mut app = module_with_providers(&log).await;
    app.init().await.unwrap();
    log.take();
    app.close().await.unwrap();
    assert_eq!(log.events(), phases(&["P2", "P1", "M"], &SHUTDOWN));
}

/// L2.2: a failing shutdown hook does not stop the others, and `close` returns its error.
#[tokio::test]
async fn l2_c_failing_shutdown_hook() {
    let log = Log::new();
    let setup = recording(&log).failing("R on_module_destroy");
    let mut app = created::<Flat>(setup, &log).await;
    app.init().await.unwrap();
    log.take();
    let error = app.close().await.unwrap_err();
    assert!(
        matches!(&error, AppError::Hook { hook: "on_module_destroy", source, .. }
            if source.to_string() == "R on_module_destroy"),
        "{error:?}"
    );
    assert_eq!(log.events(), phases(&["R", "B", "A"], &SHUTDOWN));
}

/// L2.1: a module registered between its providers still shuts down last.
#[tokio::test]
async fn l2_d_module_registered_between_providers() {
    let log = Log::new();
    let app = LOG.scope(log.clone(), Factory::create::<Between>()).await;
    let mut app = app.unwrap();
    app.init().await.unwrap();
    log.take();
    app.close().await.unwrap();
    let mut expected = phases(&["P2", "P1", "M"], &SHUTDOWN[..1]);
    expected.extend(phases(&["P2", "P1"], &SHUTDOWN[1..]));
    assert_eq!(log.events(), expected);
}

/// Creates A, B and R where the init hook of B, the second one, fails. Returns the result of `init`.
async fn failed_init(log: &Log) -> (App<Flat, AxumAdapter>, AppError) {
    let setup = recording(log).failing("B on_module_init");
    let mut app = created::<Flat>(setup, log).await;
    let error = app.init().await.unwrap_err();
    (app, error)
}

/// Checks that an error is the one of the init hook of B.
fn assert_b_failed(error: &AppError) {
    assert!(
        matches!(error, AppError::Hook { hook: "on_module_init", source, .. }
            if source.to_string() == "B on_module_init"),
        "{error:?}"
    );
}

/// L4: after a failing init hook, no other init or bootstrap hook runs.
#[tokio::test]
async fn l4_a_failing_init_hook() {
    let log = Log::new();
    let (_app, error) = failed_init(&log).await;
    assert_b_failed(&error);
    assert_eq!(log.events(), ["A on_module_init", "B on_module_init"]);
}

/// L4: `close` after a failed init runs the shutdown hooks of every module.
#[tokio::test]
async fn l4_b_close_after_failed_init() {
    let log = Log::new();
    let (mut app, _) = failed_init(&log).await;
    log.take();
    app.close().await.unwrap();
    assert_eq!(log.events(), phases(&["R", "B", "A"], &SHUTDOWN));
}

/// Returns the recorded events except the destruction of modules, whose order is not specified.
fn events_without_drops(log: &Log) -> Vec<String> {
    let mut events = log.take();
    events.retain(|event| !event.ends_with(" drop"));
    events
}

/// L5: when `listen` cannot initialize or bind, it runs the shutdown hooks and returns the original error.
#[tokio::test]
async fn l5_a_listen_failures() {
    let log = Log::new();
    let setup = recording(&log).failing("B on_module_init");
    let app = created::<Flat>(setup, &log).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let error = app.listen(listener).await.unwrap_err();
    assert_b_failed(&error);
    let mut expected = phases(&["A", "B"], &INIT[..1]);
    expected.extend(phases(&["R", "B", "A"], &SHUTDOWN));
    assert_eq!(events_without_drops(&log), expected);

    let app = created::<Flat>(recording(&log), &log).await;
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let error = app.listen(taken.local_addr().unwrap()).await.unwrap_err();
    assert!(
        matches!(&error, AppError::Listen { source, .. } if source.kind() == std::io::ErrorKind::AddrInUse),
        "{error:?}"
    );
    let mut expected = phases(&["A", "B", "R"], &INIT);
    expected.extend(phases(&["R", "B", "A"], &SHUTDOWN));
    assert_eq!(events_without_drops(&log), expected);
}

/// L5.1: when an init hook fails, `create_application_context` runs the shutdown hooks and returns the error.
/// Known difference: NestJS does not run them.
#[tokio::test]
async fn l5_b_context_with_failing_hook() {
    let log = Log::new();
    let setup = recording(&log).failing("B on_module_init");
    let error = create_context::<Flat>(setup).await.err().unwrap();
    assert_b_failed(&error);
    let mut expected = phases(&["A", "B", "R"], &["create"]);
    expected.extend(phases(&["A", "B"], &INIT[..1]));
    expected.extend(phases(&["R", "B", "A"], &SHUTDOWN));
    assert_eq!(events_without_drops(&log), expected);
}

/// L6: a second `close` does not run the hooks again.
/// Known difference: NestJS runs them again once the first `close` has settled (`shutdown` in
/// `packages/core/nest-application-context.ts` resets `shutdownPromise`).
#[tokio::test]
async fn l6_a_close_twice() {
    let log = Log::new();
    let mut app = created::<Flat>(recording(&log), &log).await;
    app.init().await.unwrap();
    log.take();
    app.close().await.unwrap();
    app.close().await.unwrap();
    assert_eq!(log.events(), phases(&["R", "B", "A"], &SHUTDOWN));
}

/// L7: after a failed hook or an invalid route, another `init` returns `InitFailed` and runs no hook.
#[tokio::test]
async fn l6_b_init_after_failure() {
    let log = Log::new();
    let (mut app, _) = failed_init(&log).await;
    log.take();
    let after_hook = app.init().await.unwrap_err();

    let route = |handler| RouteBuilder::get(":").handler(handler);
    let mut handler = Some(log.handler());
    let setup = Setup::new(move |_, module| {
        let routes = ControllerBuilder::new("").route(route(handler.take().unwrap()));
        module.controller(&Arc::new(TestController), routes);
    });
    let mut app = created::<Node<'R'>>(setup.hooks(&log), &log).await;
    let first = app.init().await.unwrap_err();
    assert!(matches!(first, AppError::InvalidRoute { .. }), "{first:?}");
    let after_route = app.init().await.unwrap_err();

    assert_eq!(log.take().len(), 0);
    let both = [after_hook, after_route];
    assert!(
        both.iter()
            .all(|error| matches!(error, AppError::InitFailed)),
        "{both:?}"
    );
}

/// L7.1: after `close`, `init` and `listen` return `Closed` and run no hook.
#[tokio::test]
async fn l6_c_use_after_close() {
    let log = Log::new();
    let mut app = created::<Flat>(recording(&log), &log).await;
    app.close().await.unwrap();
    log.take();
    let after_close = app.init().await;

    let mut app = created::<Flat>(recording(&log), &log).await;
    app.init().await.unwrap();
    app.close().await.unwrap();
    log.take();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // The limit only matters when the application wrongly serves.
    let limit = std::time::Duration::from_secs(1);
    let listening = tokio::time::timeout(limit, app.listen(listener)).await;
    let after_init = listening.expect("`listen` served a closed application");
    let both = [after_close, after_init];
    assert!(
        both.iter()
            .all(|result| matches!(result, Err(AppError::Closed))),
        "{both:?}"
    );
    assert_eq!(events_without_drops(&log).len(), 0);
}

/// L5 and L7: `listen` after a failed `init` returns `InitFailed` without repeating init hooks, and still runs
/// the shutdown hooks, because it owns the application.
#[tokio::test]
async fn l5_c_listen_after_failed_init() {
    let log = Log::new();
    let (app, _) = failed_init(&log).await;
    log.take();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let error = within("listen returns", app.listen(listener))
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::InitFailed), "{error:?}");
    let expected = phases(&["R", "B", "A"], &SHUTDOWN);
    assert_eq!(events_without_drops(&log), expected);
}

/// L7 and L5: an `init` dropped during a hook counts as failed. Neither `init` nor `listen` runs an init hook
/// again, both return `InitFailed`, and `listen` still runs the shutdown hooks.
#[tokio::test]
async fn l5_d_dropped_init() {
    let (log, gate) = (Log::new(), Gate::default());
    let (events, waiting) = (log.clone(), gate.clone());
    let setup = Setup::new(move |_, module| {
        let provider = Provider::new("P", &events).gate("on_module_init", &waiting);
        provider.register(module);
    });
    let mut app = created::<Node<'R'>>(setup.hooks(&log), &log).await;
    tokio::select! {
        result = app.init() => panic!("`init` ended before its hook: {result:?}"),
        () = gate.reached(1) => {}
    }
    assert_eq!(log.take(), ["P on_module_init"]);

    let second = app.init().await;
    assert!(matches!(second, Err(AppError::InitFailed)), "{second:?}");
    assert_eq!(log.take().len(), 0);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let listening = within("listen returns", app.listen(listener)).await;
    assert!(
        matches!(listening, Err(AppError::InitFailed)),
        "{listening:?}"
    );
    assert_eq!(events_without_drops(&log), phases(&["P", "R"], &SHUTDOWN));
}

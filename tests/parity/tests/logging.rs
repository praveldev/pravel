//! Log messages of the framework: rules R3.4 and P9.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `ROUTE_MAPPED_MESSAGE` in `packages/core/helpers/messages.ts`.
//!
//! Every test of this file installs a [`Recorder`] and runs on one thread. The file is a program of its own,
//! because `tracing` caches for the whole process whether anybody listens to a message.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{fmt, sync::Arc};

use pravel::prelude::*;
use pravel_parity::*;
use tokio::net::TcpListener;
use tracing::{
    Event, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::DefaultGuard,
};

/// Subscriber that records the events of pravel as `<level> <message>`.
struct Recorder(Log);

impl Recorder {
    /// Starts recording into `log` on this thread, until the guard is dropped.
    fn install(log: &Log) -> DefaultGuard {
        tracing::subscriber::set_default(Self(log.clone()))
    }
}

impl Subscriber for Recorder {
    /// Accepts what pravel logs and ignores its dependencies.
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("pravel")
    }

    /// Gives every span the same ID, because spans are not recorded.
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    /// Ignores span fields.
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    /// Ignores relations between spans.
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    /// Records the level and the message.
    fn event(&self, event: &Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        let level = event.metadata().level();
        self.0.push(format!("{level} {}", message.0));
    }

    /// Ignores entering a span.
    fn enter(&self, _: &span::Id) {}

    /// Ignores leaving a span.
    fn exit(&self, _: &span::Id) {}
}

/// Text of an event.
struct Message(String);

impl Visit for Message {
    /// Keeps the field named `message`.
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

/// Creates an application with the given `GET` routes on the controller `cats`, and one provider P.
async fn cats(paths: &'static [&'static str], log: &Log) -> App<Node<'R'>, AxumAdapter> {
    let events = log.clone();
    let setup = Setup::new(move |_, module| {
        let routes = paths
            .iter()
            .fold(ControllerBuilder::new("cats"), |routes, path| {
                routes.route(RouteBuilder::get(path).handler(events.handler()))
            });
        module.controller(&Arc::new(TestController), routes);
        Provider::new("P", &events).register(module);
    });
    create(setup).await.unwrap()
}

/// R3.4: `init` logs each route once, in registration order and with the prefix, before the first init hook.
#[tokio::test]
async fn r3_g_mapped_routes() {
    let log = Log::new();
    let _recording = Recorder::install(&log);
    let mut app = cats(&[":id", ""], &log).await;
    app.set_global_prefix("api");
    log.take();
    app.init().await.unwrap();
    let expected = [
        "INFO Mapped {/api/cats/:id, GET} route",
        "INFO Mapped {/api/cats, GET} route",
        "P on_module_init",
        "P on_application_bootstrap",
    ];
    assert_eq!(log.take(), expected);

    let mut app = cats(&["", ":id", ":name"], &log).await;
    log.take();
    let error = app.init().await.unwrap_err();
    assert!(
        matches!(error, AppError::DuplicateRoute { .. }),
        "{error:?}"
    );
    assert_eq!(log.take().len(), 0);
}

/// R3.4: `listen` logs its address once it is bound, after the init and bootstrap hooks.
#[tokio::test]
async fn r3_h_listening_address() {
    let log = Log::new();
    let _recording = Recorder::install(&log);
    let app = cats(&[], &log).await;
    let handle = app.shutdown_handle();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    log.take();
    let server = tokio::spawn(app.listen(listener));
    // An answer proves that `listen` has got past its start.
    within("first answer", get_over_tcp(address, "/")).await;
    let expected = [
        "P on_module_init".to_owned(),
        "P on_application_bootstrap".to_owned(),
        format!("INFO listening on {address}"),
    ];
    assert_eq!(log.take(), expected);
    handle.shutdown();
    within("listen returns", server).await.unwrap().unwrap();
}

/// P9: each global setting changed after `init` logs a warning that names it.
#[tokio::test]
async fn p9_e_warnings_after_init() {
    let log = Log::new();
    let _recording = Recorder::install(&log);
    let mut app = cats(&[], &log).await;
    app.init().await.unwrap();
    log.take();
    app.use_global_guards(log.guard("guard"))
        .use_global_interceptors(log.interceptor("interceptor"))
        .use_global_pipes(log.pipe("pipe"))
        .use_global_filters(log.filter::<Exception>("filter"))
        .set_global_prefix("api")
        .set_body_limit(1);
    let settings = [
        "use_global_guards",
        "use_global_interceptors",
        "use_global_pipes",
        "use_global_filters",
        "set_global_prefix",
        "set_body_limit",
    ];
    let expected = settings.map(|name| format!("WARN `{name}` has no effect after `init`"));
    assert_eq!(log.events(), expected);
}

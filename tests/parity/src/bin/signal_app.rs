//! Child process of the signal tests: serves until a signal arrives, then prints its lifecycle.
//!
//! ```text
//! signal_app serve            prints its address, then serves with shutdown hooks enabled
//! signal_app serve-no-hooks   same, without `enable_shutdown_hooks`
//! signal_app listen <address> prints `waiting` in an init hook and expects SIGTERM there; `listen` initializes
//! signal_app init <address>   same, but calls `init` before `listen`
//! signal_app listen-failing <address>   same as `listen`, but the init hook fails after the signal
//! signal_app init-failing <address>     same as `init`, but the init hook fails after the signal
//! signal_app class            like `serve`, for hooks written as methods of a class block; prints them
//! ```
#![allow(clippy::unwrap_used)]

use std::{net::SocketAddr, process::ExitCode, sync::Arc};

use pravel::prelude::*;
use pravel_parity::{
    Log, Node, Provider, Setup, TestController, create, record, start_journal, take_journal,
};
use tokio::net::TcpListener;

/// Provider whose init hook lasts until SIGTERM arrives.
struct SignalWaiter {
    log: Log,
    failing: bool,
}

impl OnModuleInit for SignalWaiter {
    /// Announces itself, waits for SIGTERM and records that it finished. Fails when told to.
    async fn on_module_init(&self) -> Result<()> {
        self.log.push("W started");
        let caught = catches_sigterm();
        println!("waiting");
        if !caught {
            // Listening here would hide that the application did not install its own handler:
            // without one, the signal must end the process.
            std::future::pending::<()>().await;
        }
        wait_for_sigterm().await?;
        if self.failing {
            self.log.push("W failed");
            return Err(InternalServerErrorException::new("W failed").into());
        }
        self.log.push("W finished");
        Ok(())
    }
}

/// Reports whether this process already has a handler for SIGTERM, according to Linux.
fn catches_sigterm() -> bool {
    const SIGTERM: u32 = 15;
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mask = status.lines().find_map(|line| line.strip_prefix("SigCgt:"));
    let mask = mask.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
    mask.is_some_and(|mask| mask & (1 << (SIGTERM - 1)) != 0)
}

/// Waits for SIGTERM. Tokio wakes the listeners of a signal one after another, but on the thread of the
/// runtime, so with a single thread the application's own listener knows about it before any task continues.
#[cfg(unix)]
async fn wait_for_sigterm() -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    signal(SignalKind::terminate())?.recv().await;
    Ok(())
}

/// Fails: the platform has no SIGTERM.
#[cfg(not(unix))]
async fn wait_for_sigterm() -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Answers the ping and records its shutdown hooks, all written in the block of the class.
#[controller]
impl Hooked {
    /// Answers once the application serves.
    #[get("ping")]
    async fn ping() -> &'static str {
        "pong"
    }

    /// Records the hook, which has no signal.
    async fn on_module_destroy() -> Result<()> {
        record("on_module_destroy");
        Ok(())
    }

    /// Records the signal.
    async fn before_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> {
        record(format!("before_application_shutdown {signal:?}"));
        Ok(())
    }

    /// Records the signal.
    async fn on_application_shutdown(signal: Option<ShutdownSignal>) -> Result<()> {
        record(format!("on_application_shutdown {signal:?}"));
        Ok(())
    }
}

/// Lists the controller.
#[module(controllers = [Hooked])]
struct HookedModule;

/// Serves [`HookedModule`] until a signal arrives, then prints what its hooks recorded.
async fn serve_class() -> Result<ExitCode, AppError> {
    start_journal();
    let mut app = Factory::create::<HookedModule>().await?;
    app.enable_shutdown_hooks();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("{}", listener.local_addr()?);
    app.listen(listener).await?;
    for event in take_journal() {
        println!("{event}");
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs the mode given on the command line, then prints the recorded events and the error of `listen`.
/// The error of a direct `init` is recorded as an event.
/// Exits with 1 when `listen` failed. Fails when the application cannot be created.
///
/// It runs on one thread, see [`wait_for_sigterm`]: with several, the init hook could finish before the
/// application had noticed the same signal.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode, AppError> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mode = arguments.first().map_or("serve", String::as_str).to_owned();
    let address: Option<SocketAddr> = arguments.get(1).map(|address| address.parse().unwrap());

    if mode == "class" {
        return serve_class().await;
    }

    let failing = mode.ends_with("-failing");

    let log = Log::new();
    let events = log.clone();
    let setup = Setup::new(move |_, module| {
        let ping = RouteBuilder::get("ping").handler(events.handler());
        let routes = ControllerBuilder::new("").route(ping);
        module.controller(&Arc::new(TestController), routes);
        if address.is_some() {
            let log = events.clone();
            module.on_module_init(&Arc::new(SignalWaiter { log, failing }));
            Provider::new("P", &events).register(module);
        }
    });
    let mut app = create::<Node<'R'>>(setup.hooks(&log)).await?;
    if mode != "serve-no-hooks" {
        app.enable_shutdown_hooks();
    }
    if mode.starts_with("init")
        && let Err(error) = app.init().await
    {
        log.push(error.to_string());
    }
    let result = match address {
        Some(address) => app.listen(address).await,
        None => {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            println!("{}", listener.local_addr()?);
            app.listen(listener).await
        }
    };
    for event in log.events() {
        println!("{event}");
    }
    Ok(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("{error}");
            ExitCode::FAILURE
        }
    })
}

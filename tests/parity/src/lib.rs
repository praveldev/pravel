//! Behaviour tests comparing pravel with NestJS. The scenarios live in `docs/design/0.1-tests.md` and
//! `docs/design/0.2-tests.md`.
//!
//! This library holds the helpers. They use the public API of pravel only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod components;
mod http;
mod journal;
mod modules;
mod name_clashes;
mod recorder;
mod rpc;

pub use components::{
    Filter, FnInterceptor, Guard, Log, RecordingPipe, TestController, filter, guard, interceptor,
};
pub use http::{
    Answer, Call, Wire, call, connect, dispatch, exchange, get_over_tcp, poll_once, read, send,
    within,
};
pub use journal::{Step, launch, launch_error, record, serve, start_journal, take_journal};
pub use modules::{
    Gate, Node, Provider, Setup, app, create, create_context, create_with, router, start,
};
pub use recorder::Recorder;
pub use rpc::{
    Frame, Hybrid, Peer, Raw, Service, failure, frame, http_get, internal_error, request, response,
    routes_setup, serve_routes, start_hybrid, start_service, utf16_len,
};

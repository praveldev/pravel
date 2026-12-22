//! Sample pravel microservice, HTTP gateway and hybrid application.
//!
//! The code is laid out like a NestJS project, one file per role:
//!
//! - [`math`] is the service: a controller of message and event handlers, two providers and a module.
//! - [`gateway`] is an HTTP application that calls the service through a `ClientProxy`.
//! - [`hybrid`] serves HTTP and messages from one process.
//!
//! The code lives in a library, so that the three programs in `src/bin` and the tests can use it.

pub mod config;
pub mod gateway;
pub mod hybrid;
pub mod math;

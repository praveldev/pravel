//! Mistakes that must not compile (C5 of the design notes).
//!
//! A `compile_fail` test passes on any error, so each one is followed by a twin that compiles and differs
//! only in the line marked `MARK`. The expected causes were checked by hand.

/// C5-a: a message has no HTTP status (E0599, no method `http_code` on a route of another transport).
///
/// ```compile_fail,E0599
/// # use pravel_common::StatusCode;
/// # use pravel_microservices::message_pattern;
/// let route = message_pattern("x").http_code(StatusCode::OK); // MARK
/// ```
///
/// The twin compiles:
///
/// ```
/// # use pravel_common::StatusCode;
/// # use pravel_microservices::message_pattern;
/// let route = message_pattern("x"); // MARK
/// ```
pub struct C5a;

/// C5-b: `listen` takes the application, so it cannot be used again (E0382).
///
/// ```compile_fail,E0382
/// # use pravel_core::Module;
/// # use pravel_microservices::Microservice;
/// async fn run<M: Module>(service: Microservice<M>) {
///     let _ = service.listen().await;
///     let _ = service.listen().await; // MARK
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use pravel_core::Module;
/// # use pravel_microservices::Microservice;
/// async fn run<M: Module>(service: Microservice<M>) {
///     let _ = service.listen().await; // MARK
/// }
/// ```
pub struct C5b;

/// C5-c: a client of one service is not a client of another (E0308).
///
/// ```compile_fail,E0308
/// # use std::sync::Arc;
/// # use pravel_microservices::ClientProxy;
/// enum Math {}
/// enum Users {}
/// fn needs_users(_: Arc<ClientProxy<Users>>) {}
/// fn given(math: Arc<ClientProxy<Math>>) {
///     needs_users(math); // MARK
/// }
/// ```
///
/// The twin compiles:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_microservices::ClientProxy;
/// enum Math {}
/// enum Users {}
/// fn needs_users(_: Arc<ClientProxy<Users>>) {}
/// fn given(users: Arc<ClientProxy<Users>>) {
///     needs_users(users); // MARK
/// }
/// ```
pub struct C5c;

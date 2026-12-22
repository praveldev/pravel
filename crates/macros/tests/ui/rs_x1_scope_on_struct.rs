//! RS-X1: a request-scoped struct.

use pravel::prelude::*;

/// Has no `new`.
#[injectable(scope = REQUEST)]
struct TenantDb;

/// Provides the class.
#[module(providers = [RequestProvider<TenantDb>])]
struct AppModule;

/// Never runs.
fn main() {}

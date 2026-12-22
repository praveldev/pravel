//! RS-X2: scopes that pravel does not have.

use pravel::prelude::*;

/// Has the third scope of NestJS.
#[injectable(scope = TRANSIENT)]
struct Clock;

/// Has another key.
#[injectable(durable = true)]
struct Pool;

/// Never runs.
fn main() {}

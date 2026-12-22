//! T12: `use_value` without the trait, or with another type than its token.

use pravel::prelude::*;

/// Gives the time.
trait Clock: Send + Sync {}

/// Clock that does not implement the trait.
struct SystemClock;

/// Provides the value as the trait.
#[module(providers = [{ provide: dyn Clock, use_value: SystemClock }])]
struct A;

/// Provides a value as another struct.
#[module(providers = [{ provide: SystemClock, use_value: 5 }])]
struct B;

/// Never runs.
fn main() {}

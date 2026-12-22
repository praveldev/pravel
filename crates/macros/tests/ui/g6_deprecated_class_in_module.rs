//! G6: a module that lists a deprecated class uses it, so rustc warns about the entry. The class itself causes nothing.

#![deny(deprecated)]

use pravel::prelude::*;

/// Deprecated provider.
#[deprecated]
#[injectable]
struct Clock;

/// Uses the provider.
#[module(providers = [Clock])]
struct Root;

/// Never runs.
fn main() {}

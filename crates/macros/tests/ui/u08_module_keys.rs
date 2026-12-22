//! U8: an unknown key, a repeated key, and `:` instead of `=`.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Misspells `providers`.
#[module(provider = [Database])]
struct A;

/// Repeats a key.
#[module(providers = [Database], providers = [])]
struct B;

/// Uses the syntax of NestJS.
#[module(providers: [Database])]
struct C;

/// Never runs.
fn main() {}

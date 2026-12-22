//! U46: a type parameter of a module that may not live as long as the application.

use pravel::prelude::*;

/// Has a parameter without a bound.
#[module]
struct Generic<T>;

/// Imports it.
#[module(imports = [Generic<u8>])]
struct Root;

/// Never runs.
fn main() {}
